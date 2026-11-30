package de.snap.mobile

import android.content.Context
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.util.Base64
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_STRONG
import androidx.biometric.BiometricManager.Authenticators.DEVICE_CREDENTIAL
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import org.json.JSONObject
import java.io.File
import java.security.KeyStore
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Tresor per Biometrie bzw. Bildschirmsperre entsperren (Entscheidung des Nutzers 2026-11-30).
 *
 * - Ein 256-Bit-Geräteschlüssel (Zufall) verpackt den Tresorschlüssel im Kern (drittes Fach).
 *   Er wird hier erzeugt, mit einem Android-Keystore-Schlüssel (AES-GCM, im Sicherheitschip,
 *   möglichst StrongBox) verschlüsselt und nur so gespeichert (`vault-device`, privat).
 * - Der Keystore-Schlüssel ist nur nach Prüfung nutzbar: Biometrie der Klasse „Strong“, ab
 *   Android 11 auch die Bildschirmsperre (PIN/Muster/Passwort), je Benutzung. Ein neu
 *   hinzugefügter Fingerabdruck macht ihn ungültig → einmal wieder das Passwort.
 * - Der Geräteschlüssel geht nach dem Entschlüsseln direkt an den Kern (nicht an die Oberfläche)
 *   und wird danach überschrieben. Der Kern gibt ihn nie zurück.
 */
object BiometricVault {
  private const val ALIAS = "snap-vault-device"
  private const val BLOB = "vault-device"
  private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

  private fun authenticators(): Int =
    if (Build.VERSION.SDK_INT >= 30) BIOMETRIC_STRONG or DEVICE_CREDENTIAL else BIOMETRIC_STRONG

  /** Kann das Gerät so prüfen? (eingerichtete Biometrie bzw. Bildschirmsperre) */
  fun available(ctx: Context): Boolean =
    BiometricManager.from(ctx).canAuthenticate(authenticators()) == BiometricManager.BIOMETRIC_SUCCESS

  private fun blobFile(ctx: Context) = File(ctx.filesDir, BLOB)

  fun configured(ctx: Context): Boolean = blobFile(ctx).isFile

  private fun keyStore() = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }

  private fun newKey(strongBox: Boolean): SecretKey {
    val b = KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
      .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
      .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
      .setKeySize(256)
      .setUserAuthenticationRequired(true)
      .setInvalidatedByBiometricEnrollment(true)
    if (Build.VERSION.SDK_INT >= 30) {
      // Jede Benutzung braucht eine frische Prüfung (Biometrie oder Bildschirmsperre)
      b.setUserAuthenticationParameters(0, KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL)
    }
    if (strongBox && Build.VERSION.SDK_INT >= 28) b.setIsStrongBoxBacked(true)
    val g = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
    g.init(b.build())
    return g.generateKey()
  }

  private fun createKey(): SecretKey =
    try { newKey(true) } catch (_: Throwable) { newKey(false) }

  private fun deleteKey() {
    try { keyStore().deleteEntry(ALIAS) } catch (_: Throwable) {}
  }

  private fun prompt(act: FragmentActivity, title: String, cipher: Cipher, onOk: (Cipher) -> Unit, onErr: (String) -> Unit) {
    val info = BiometricPrompt.PromptInfo.Builder()
      .setTitle(title)
      .setAllowedAuthenticators(authenticators())
      .apply { if (Build.VERSION.SDK_INT < 30) setNegativeButtonText(act.getString(android.R.string.cancel)) }
      .build()
    val p = BiometricPrompt(act, ContextCompat.getMainExecutor(act), object : BiometricPrompt.AuthenticationCallback() {
      override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
        val c = result.cryptoObject?.cipher ?: return onErr("Prüfung ohne Schlüssel")
        onOk(c)
      }
      override fun onAuthenticationError(code: Int, msg: CharSequence) = onErr(msg.toString())
    })
    p.authenticate(info, BiometricPrompt.CryptoObject(cipher))
  }

  /** Antwort des Kerns: Fehlermeldung oder null bei Erfolg. */
  private suspend fun request(ctx: Context, json: String): String? {
    val raw = CoreHolder.get(ctx.applicationContext).request(json)
    val obj = JSONObject(raw)
    val key = obj.keys().next()
    return if (key == "Error") obj.getJSONObject(key).optString("message", "Fehler") else null
  }

  /**
   * Einrichten: Passwort (für den Kern) und eine Prüfung per Biometrie/Bildschirmsperre.
   * `done(null)` bei Erfolg, sonst mit Fehlermeldung.
   */
  fun enable(act: FragmentActivity, title: String, password: String, done: (String?) -> Unit) {
    val ctx = act.applicationContext
    val cipher = try {
      deleteKey()
      Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, createKey()) }
    } catch (e: Throwable) {
      return done("Biometrie ist auf diesem Gerät nicht nutzbar: ${e.message}")
    }
    prompt(act, title, cipher, { c ->
      val secret = ByteArray(32).also { SecureRandom().nextBytes(it) }
      val sealed = try { c.doFinal(secret) } catch (e: Throwable) { secret.fill(0); return@prompt done(e.message) }
      val iv = c.iv
      scope.launch {
        try {
          val b64 = Base64.encodeToString(secret, Base64.NO_WRAP)
          val body = JSONObject().put("VaultDeviceEnable", JSONObject().put("password", password).put("secret", b64))
          val err = request(ctx, body.toString())
          if (err == null) {
            // Nur IV und Chiffrat speichern (privat, 0600)
            val f = blobFile(ctx)
            f.writeBytes(byteArrayOf(iv.size.toByte()) + iv + sealed)
            f.setReadable(false, false); f.setReadable(true, true)
            done(null)
          } else {
            deleteKey()
            done(err)
          }
        } catch (e: Throwable) {
          deleteKey()
          done(e.message)
        } finally {
          secret.fill(0)
        }
      }
    }, { msg -> deleteKey(); done(msg) })
  }

  /** Entsperren nach Prüfung. `done(null)` bei Erfolg. */
  fun unlock(act: FragmentActivity, title: String, done: (String?) -> Unit) {
    val ctx = act.applicationContext
    val data = try { blobFile(ctx).readBytes() } catch (_: Throwable) { return done("Biometrie ist nicht eingerichtet.") }
    val ivLen = data.firstOrNull()?.toInt() ?: 0
    if (ivLen !in 12..16 || data.size < 1 + ivLen + 16) return done("Biometrie ist nicht eingerichtet.")
    val iv = data.copyOfRange(1, 1 + ivLen)
    val sealed = data.copyOfRange(1 + ivLen, data.size)
    val cipher = try {
      val key = keyStore().getKey(ALIAS, null) as? SecretKey ?: throw KeyPermanentlyInvalidatedException()
      Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, iv)) }
    } catch (_: KeyPermanentlyInvalidatedException) {
      // Neuer Fingerabdruck o. Ä.: Fach entfernen, wieder mit Passwort
      disable(ctx)
      return done("Die Biometrie hat sich geändert – bitte einmal mit dem Passwort entsperren und neu einrichten.")
    } catch (e: Throwable) {
      return done(e.message)
    }
    prompt(act, title, cipher, { c ->
      val secret = try { c.doFinal(sealed) } catch (e: Throwable) { return@prompt done(e.message) }
      scope.launch {
        try {
          val b64 = Base64.encodeToString(secret, Base64.NO_WRAP)
          done(request(ctx, JSONObject().put("VaultDeviceUnlock", JSONObject().put("secret", b64)).toString()))
        } catch (e: Throwable) {
          done(e.message)
        } finally {
          secret.fill(0)
        }
      }
    }, done)
  }

  /** Abschalten: Keystore-Schlüssel, gespeichertes Chiffrat und Fach im Kern entfernen. */
  fun disable(ctx: Context) {
    deleteKey()
    blobFile(ctx).delete()
    scope.launch {
      try { request(ctx, "\"VaultDeviceDisable\"") } catch (_: Throwable) {}
    }
  }
}
