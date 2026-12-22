package de.snap.mobile

import android.app.BroadcastOptions
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Binder
import android.os.Build
import android.os.IBinder
import java.nio.ByteBuffer
import java.security.MessageDigest
import java.security.SecureRandom
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONObject

/**
 * Erreichbar bleiben, wenn die App zu ist: Wecken gekoppelter Geräte über UnifiedPush
 * (siehe `core/src/push.rs`). Der Gegenstelle wird die eigene Push-Adresse samt gemeinsamem
 * Weck-Schlüssel über die schon authentifizierte Operation `PushSet` hinterlegt (hier über die
 * Kern-Befehle `PushRegister`/`PushUnregister`). Eine eingehende Weck-Nachricht fährt den
 * Kern-Endpunkt kurz hoch ([PushServeService]), danach läuft der Zugriff wie immer.
 *
 * - Ohne Google-Dienste: Der Nutzer wählt selbst einen Verteiler (z. B. ntfy), direkt über die
 *   Intents der UnifiedPush-Spezifikation angesprochen (keine Bibliothek).
 * - Je gekoppeltem Gerät eine eigene Anmeldung mit geheimem Zufalls-Token und ein eigener,
 *   zufälliger Weck-Schlüssel (anders als bei Drop nicht abgeleitet). Beides bleibt auf dem Gerät.
 * - Eingaben aus der Luft sind feindlich: feste Länge/Version, Vergleich in konstanter Zeit,
 *   Drosselung (höchstens alle 20 s, 30-mal je Stunde).
 */
object Push {
  private const val REGISTER = "org.unifiedpush.android.distributor.REGISTER"
  private const val UNREGISTER = "org.unifiedpush.android.distributor.UNREGISTER"
  private const val MESSAGE_ACK = "org.unifiedpush.android.distributor.MESSAGE_ACK"
  const val NEW_ENDPOINT = "org.unifiedpush.android.connector.NEW_ENDPOINT"
  const val REGISTRATION_FAILED = "org.unifiedpush.android.connector.REGISTRATION_FAILED"
  const val UNREGISTERED = "org.unifiedpush.android.connector.UNREGISTERED"
  const val MESSAGE = "org.unifiedpush.android.connector.MESSAGE"
  private const val FEATURE_BYTES = "org.unifiedpush.android.distributor.feature.BYTES_MESSAGE"

  private const val PREFS = "snap_push"
  private const val K_ENABLED = "enabled"
  private const val K_DIST = "distributor"
  private const val P_TOKEN = "t:" // + Token → Geräte-node_id
  private const val P_DEVICE = "d:" // + Gerät → Token
  private const val P_KEY = "k:" // + Gerät → Weck-Schlüssel (hex)
  private const val P_REGISTERED = "r:" // + Gerät → letzte Anmeldung (ms)
  private const val REREGISTER_MS = 24 * 3_600_000L
  private const val MAX_ENDPOINT = 512
  private const val MAX_DEVICES = 200
  private const val EPOCH_SECS = 900L
  private const val MIN_GAP_MS = 20_000L
  private const val MAX_PER_HOUR = 30
  private const val K_LAST_WAKE = "last_wake"
  private const val K_WAKES = "wakes"
  private const val K_WAKES_SINCE = "wakes_since"

  private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
  private val lock = Mutex()
  private val random = SecureRandom()

  private fun prefs(ctx: Context) = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

  fun enabled(ctx: Context) = prefs(ctx).getBoolean(K_ENABLED, false)

  /** Installierte Push-Verteiler (Paketnamen). */
  fun distributors(ctx: Context): List<String> = try {
    @Suppress("DEPRECATION")
    ctx.packageManager.queryBroadcastReceivers(Intent(REGISTER), 0)
      .filter { it.activityInfo.exported && it.activityInfo.packageName != ctx.packageName }
      .map { it.activityInfo.packageName }
      .distinct()
  } catch (_: Throwable) {
    emptyList()
  }

  private fun distributor(ctx: Context): String? {
    val all = distributors(ctx)
    val saved = prefs(ctx).getString(K_DIST, null)
    return if (saved != null && saved in all) saved else all.firstOrNull()
  }

  fun distributorLabel(ctx: Context): String? {
    val pkg = distributor(ctx) ?: return null
    return try {
      val pm = ctx.packageManager
      pm.getApplicationLabel(pm.getApplicationInfo(pkg, 0)).toString().take(40)
    } catch (_: Throwable) {
      pkg
    }
  }

  fun setEnabled(ctx: Context, on: Boolean) {
    prefs(ctx).edit().putBoolean(K_ENABLED, on).apply()
    syncAsync(ctx)
  }

  fun syncAsync(ctx: Context) {
    val app = ctx.applicationContext
    scope.launch {
      try {
        sync(app)
      } catch (e: Throwable) {
        android.util.Log.w("SnapPush", "Push abgleichen: ${e.message}")
      }
    }
  }

  fun deviceFor(ctx: Context, token: String): String? =
    if (token.length in 16..128) prefs(ctx).getString(P_TOKEN + token, null) else null

  private fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it) }

  private fun unhex(s: String): ByteArray? {
    if (s.length != 64 || !s.all { it in '0'..'9' || it in 'a'..'f' }) return null
    return ByteArray(32) { i -> s.substring(i * 2, i * 2 + 2).toInt(16).toByte() }
  }

  /** Weck-Tag wie im Kern (`push.rs`): HMAC-SHA256("snap-wake-v1" ‖ Epoche)[..8]. */
  private fun tag(key: ByteArray, epoch: Long): ByteArray {
    val mac = Mac.getInstance("HmacSHA256")
    mac.init(SecretKeySpec(key, "HmacSHA256"))
    mac.update("snap-wake-v1".toByteArray(Charsets.US_ASCII))
    mac.update(ByteBuffer.allocate(8).putLong(epoch).array())
    return mac.doFinal().copyOf(8)
  }

  /**
   * Anmeldungen an die gekoppelten Geräte angleichen: jedes Gerät anmelden (eigenes Token, eigener
   * Weck-Schlüssel), entfernte abmelden. Aus ist aus: dann nichts anfassen, außer es gibt noch
   * Anmeldungen zum Zurücknehmen.
   */
  suspend fun sync(ctx: Context) = lock.withLock {
    val p = prefs(ctx)
    val dist = if (enabled(ctx)) distributor(ctx) else null
    val registered = p.all.keys.filter { it.startsWith(P_DEVICE) }.map { it.removePrefix(P_DEVICE) }
    if (dist == null && registered.isEmpty()) return@withLock
    val core = CoreHolder.get(ctx)
    val wanted: Set<String> = if (dist == null) {
      emptySet()
    } else {
      val res = JSONObject(core.request("\"PairList\""))
      val arr = res.optJSONObject("PairList")?.optJSONArray("devices")
      buildSet {
        for (i in 0 until minOf(arr?.length() ?: 0, MAX_DEVICES)) {
          (arr!!.optJSONObject(i))?.optString("node_id")?.takeIf { it.isNotEmpty() }?.let { add(it) }
        }
      }
    }
    val oldDist = p.getString(K_DIST, null)
    for (device in registered) {
      if (device in wanted && dist == oldDist) continue
      val token = p.getString(P_DEVICE + device, null) ?: continue
      if (oldDist != null) send(ctx, unregisterIntent(ctx, oldDist, token))
      forget(ctx, device, token)
      try {
        core.request(JSONObject().put("PushUnregister", JSONObject().put("device", device)).toString())
      } catch (_: Throwable) {}
    }
    if (dist == null) return@withLock
    p.edit().putString(K_DIST, dist).apply()
    val now = System.currentTimeMillis()
    for (device in wanted) {
      var token = p.getString(P_DEVICE + device, null)
      if (token != null && now - p.getLong(P_REGISTERED + device, 0) < REREGISTER_MS) continue
      if (token == null) {
        token = hex(ByteArray(32).also { random.nextBytes(it) })
        val key = hex(ByteArray(32).also { random.nextBytes(it) })
        p.edit().putString(P_TOKEN + token, device).putString(P_DEVICE + device, token).putString(P_KEY + device, key).apply()
      }
      p.edit().putLong(P_REGISTERED + device, now).apply()
      send(ctx, registerIntent(ctx, dist, token))
    }
  }

  private fun forget(ctx: Context, device: String, token: String) {
    prefs(ctx).edit().remove(P_TOKEN + token).remove(P_DEVICE + device).remove(P_KEY + device).remove(P_REGISTERED + device).apply()
  }

  private fun identity(ctx: Context): PendingIntent =
    PendingIntent.getBroadcast(ctx, 0, Intent("org.unifiedpush.dummy_app"), PendingIntent.FLAG_IMMUTABLE)

  private fun registerIntent(ctx: Context, dist: String, token: String) = Intent(REGISTER).setPackage(dist)
    .putExtra("token", token)
    .putExtra("features", arrayOf(FEATURE_BYTES))
    .putExtra("application", ctx.packageName)
    .putExtra("pi", identity(ctx))
    .putExtra("message", "Snap")

  private fun unregisterIntent(ctx: Context, dist: String, token: String) = Intent(UNREGISTER).setPackage(dist)
    .putExtra("token", token)
    .putExtra("pi", identity(ctx))

  private fun send(ctx: Context, i: Intent) {
    try {
      if (Build.VERSION.SDK_INT >= 34) {
        ctx.sendBroadcast(i, null, BroadcastOptions.makeBasic().setShareIdentityEnabled(true).toBundle())
      } else {
        ctx.sendBroadcast(i)
      }
    } catch (e: Throwable) {
      android.util.Log.w("SnapPush", "Push-Verteiler: ${e.message}")
    }
  }

  fun ack(ctx: Context, token: String, id: String?) {
    val dist = prefs(ctx).getString(K_DIST, null) ?: return
    if (id == null || id.length > 256) return
    send(ctx, Intent(MESSAGE_ACK).setPackage(dist).putExtra("token", token).putExtra("id", id))
  }

  /** Neue Adresse vom Verteiler → an den Kern (prüft sie und hinterlegt sie beim Gerät). */
  fun onEndpoint(ctx: Context, device: String, endpoint: String?, done: () -> Unit) {
    if (endpoint != null && (endpoint.length > MAX_ENDPOINT || !endpoint.startsWith("https://"))) {
      done()
      return
    }
    scope.launch {
      try {
        val core = CoreHolder.get(ctx.applicationContext)
        if (endpoint == null) {
          core.request(JSONObject().put("PushUnregister", JSONObject().put("device", device)).toString())
        } else {
          val key = prefs(ctx).getString(P_KEY + device, null) ?: return@launch
          core.request(
            JSONObject().put(
              "PushRegister",
              JSONObject().put("device", device).put("url", endpoint).put("wake_key", key),
            ).toString(),
          )
        }
      } catch (e: Throwable) {
        android.util.Log.w("SnapPush", "Push-Adresse: ${e.message}")
      } finally {
        done()
      }
    }
  }

  fun onGone(ctx: Context, device: String, token: String, done: () -> Unit) {
    forget(ctx, device, token)
    onEndpoint(ctx, device, null, done)
  }

  /** Weck-Nachricht: genau 10 Byte, Version 1, Merkmale 0, aktuelles Tag dieses Geräts (Epoche ± 1). */
  fun verify(ctx: Context, device: String, data: ByteArray?): Boolean {
    if (!enabled(ctx)) return false
    if (data == null || data.size != 10 || data[0] != 1.toByte() || data[1] != 0.toByte()) return false
    val key = unhex(prefs(ctx).getString(P_KEY + device, null) ?: return false) ?: return false
    val t = data.copyOfRange(2, 10)
    val e = Math.floorDiv(System.currentTimeMillis() / 1000, EPOCH_SECS)
    for (d in -1L..1L) {
      if (MessageDigest.isEqual(tag(key, e + d), t)) return true
    }
    return false
  }

  /** Drosselung gegen Dauerwecken (Akku): höchstens alle 20 s und 30-mal je Stunde. */
  @Synchronized
  fun allowWake(ctx: Context): Boolean {
    val p = prefs(ctx)
    val nowMs = System.currentTimeMillis()
    if (nowMs - p.getLong(K_LAST_WAKE, 0) < MIN_GAP_MS) return false
    var since = p.getLong(K_WAKES_SINCE, 0)
    var count = p.getInt(K_WAKES, 0)
    if (nowMs - since > 3_600_000) {
      since = nowMs
      count = 0
    }
    if (count >= MAX_PER_HOUR) return false
    p.edit().putLong(K_LAST_WAKE, nowMs).putLong(K_WAKES_SINCE, since).putInt(K_WAKES, count + 1).apply()
    return true
  }
}

/** Zustellungen des Push-Verteilers (exportiert: Eingaben gelten als feindlich, siehe [Push]). */
class PushReceiver : BroadcastReceiver() {
  override fun onReceive(ctx: Context, intent: Intent) {
    try {
      val token = intent.getStringExtra("token") ?: return
      val device = Push.deviceFor(ctx, token) ?: return // fremdes Token (z. B. für Drop): ignorieren
      when (intent.action) {
        Push.NEW_ENDPOINT -> {
          Push.ack(ctx, token, intent.getStringExtra("id"))
          val endpoint = intent.getStringExtra("endpoint") ?: return
          val pending = goAsync()
          Push.onEndpoint(ctx, device, endpoint) { pending.finish() }
        }
        Push.UNREGISTERED, Push.REGISTRATION_FAILED -> {
          val pending = goAsync()
          Push.onGone(ctx, device, token) { pending.finish() }
        }
        Push.MESSAGE -> {
          Push.ack(ctx, token, intent.getStringExtra("id"))
          if (Push.verify(ctx, device, intent.getByteArrayExtra("bytesMessage")) && Push.allowWake(ctx)) {
            PushServeService.wake(ctx)
          }
        }
      }
    } catch (e: Throwable) {
      android.util.Log.w("SnapPush", "Push: ${e.message}")
    }
  }
}

/**
 * Laut Spezifikation darf sich der Verteiler kurz an diesen Dienst binden, um die App in den
 * Vordergrund zu heben – nur dann darf Android 12+ den Empfangsdienst aus dem Hintergrund starten.
 */
class PushRaiseService : Service() {
  override fun onBind(intent: Intent?): IBinder = binder

  private companion object {
    val binder = Binder()
  }
}
