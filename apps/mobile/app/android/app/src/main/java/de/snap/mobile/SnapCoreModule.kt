package de.snap.mobile

import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.Settings
import com.facebook.react.bridge.Promise
import com.facebook.react.bridge.ReactApplicationContext
import com.facebook.react.bridge.ReactContextBaseJavaModule
import com.facebook.react.bridge.ReactMethod
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import uniffi.snap_ffi.CoreOptions
import uniffi.snap_ffi.EventListener
import uniffi.snap_ffi.SnapCore
import uniffi.snap_ffi.SnapException

/**
 * Brücke zwischen der Oberfläche (React Native) und dem eingebetteten Snap-Kern (Rust, UniFFI).
 *
 * Der Kern läuft im App-Prozess und wird einmal pro Prozess gestartet ([CoreHolder]).
 * Anfragen und Antworten sind JSON im Format des Desktop-Dienstes.
 */
class SnapCoreModule(private val ctx: ReactApplicationContext) : ReactContextBaseJavaModule(ctx) {
  private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

  override fun getName() = "SnapCore"

  /** Startet den Kern (falls nötig) und abonniert Ereignisse → `snap-event`. */
  @ReactMethod
  fun start(promise: Promise) {
    scope.launch {
      try {
        val core = CoreHolder.get(ctx.applicationContext)
        CoreHolder.listen { json ->
          // Aufruf kommt von einem Rust-Thread: niemals eine Ausnahme nach außen lassen,
          // sonst beendet die JVM den Prozess.
          try {
            if (ctx.hasActiveReactInstance()) {
              ctx.emitDeviceEvent("snap-event", json)
            }
          } catch (e: Throwable) {
            android.util.Log.w("Snap", "Ereignis nicht zustellbar: ${e.message}")
          }
        }
        // Angebote auch zeigen, wenn die App im Hintergrund ist (Mitteilung bzw. Popup)
        DropNotify.install(ctx.applicationContext)
        // Push-Anmeldungen (Erreichbarkeit gekoppelter Geräte) mit den aktuellen Kopplungen abgleichen.
        Push.syncAsync(ctx.applicationContext)
        promise.resolve(core.apiVersion().toInt())
      } catch (e: SnapException) {
        promise.reject("start", e.message, e)
      } catch (e: Throwable) {
        promise.reject("start", e.message ?: e.toString(), e)
      }
    }
  }

  /** Eine Anfrage an den Kern (JSON hin, JSON zurück). */
  @ReactMethod
  fun request(json: String, promise: Promise) {
    scope.launch {
      try {
        promise.resolve(CoreHolder.get(ctx.applicationContext).request(json))
      } catch (e: Throwable) {
        promise.reject("request", e.message ?: e.toString(), e)
      }
    }
  }

  /**
   * Bericht über einen Absturz beim letzten Start (Rust-Panic, Java-Ausnahme oder Prozess beim
   * Starten des Kerns beendet). `null`, wenn alles normal war. Wird beim Lesen gelöscht.
   */
  @ReactMethod
  fun lastCrash(promise: Promise) {
    try {
      promise.resolve(CoreHolder.takeCrashReport(ctx.applicationContext))
    } catch (e: Throwable) {
      promise.resolve("Absturzbericht nicht lesbar: ${e.message}")
    }
  }

  private fun mimeOf(file: java.io.File): String =
    android.webkit.MimeTypeMap.getSingleton().getMimeTypeFromExtension(file.extension.lowercase()) ?: "*/*"

  private fun contentUri(file: java.io.File): Uri =
    androidx.core.content.FileProvider.getUriForFile(ctx, "${ctx.packageName}.files", file)

  /** Prüft einen Pfad aus der Oberfläche: absolut, ohne „..“, existierende normale Datei. */
  private fun regularFile(path: String): java.io.File? {
    val f = java.io.File(path)
    if (!f.isAbsolute || path.split('/').contains("..") || !f.isFile) return null
    return f
  }

  /** Tresor per Biometrie: verfügbar (Gerät kann prüfen) und eingerichtet. */
  @ReactMethod
  fun vaultBioState(promise: Promise) {
    val m = com.facebook.react.bridge.Arguments.createMap()
    m.putBoolean("available", BiometricVault.available(ctx))
    m.putBoolean("configured", BiometricVault.configured(ctx))
    promise.resolve(m)
  }

  /** Einrichten (Passwort + Prüfung). Der Geräteschlüssel bleibt in Kotlin/Kern. */
  @ReactMethod
  fun vaultBioEnable(password: String, title: String, promise: Promise) {
    val act = ctx.currentActivity as? androidx.fragment.app.FragmentActivity ?: return promise.reject("bio", "Keine Ansicht.")
    act.runOnUiThread {
      BiometricVault.enable(act, title, password) { err -> if (err == null) promise.resolve(true) else promise.reject("bio", err) }
    }
  }

  /** Entsperren nach Prüfung; nur Erfolg/Fehler gehen an die Oberfläche. */
  @ReactMethod
  fun vaultBioUnlock(title: String, promise: Promise) {
    val act = ctx.currentActivity as? androidx.fragment.app.FragmentActivity ?: return promise.reject("bio", "Keine Ansicht.")
    act.runOnUiThread {
      BiometricVault.unlock(act, title) { err -> if (err == null) promise.resolve(true) else promise.reject("bio", err) }
    }
  }

  @ReactMethod
  fun vaultBioDisable(promise: Promise) {
    BiometricVault.disable(ctx)
    promise.resolve(true)
  }

  /**
   * Installierte Apps, die Videos bzw. Musik abspielen (z. B. VLC) – ohne Snap selbst.
   * `kind`: "video" oder "audio". Liste `{ package, label }`, alphabetisch.
   */
  @ReactMethod
  fun mediaApps(kind: String, promise: Promise) {
    try {
      val mime = if (kind == "audio") "audio/*" else "video/*"
      val probe = Intent(Intent.ACTION_VIEW).setDataAndType(Uri.parse("content://${ctx.packageName}.files/probe"), mime)
      val pm = ctx.packageManager
      @Suppress("DEPRECATION")
      val found = pm.queryIntentActivities(probe, 0)
        .map { it.activityInfo.packageName to it.loadLabel(pm).toString() }
        .filter { it.first != ctx.packageName }
        .distinctBy { it.first }
        .sortedBy { it.second.lowercase() }
      val arr = com.facebook.react.bridge.Arguments.createArray()
      found.forEach { (pkg, label) ->
        val m = com.facebook.react.bridge.Arguments.createMap()
        m.putString("package", pkg)
        m.putString("label", label.take(80))
        arr.pushMap(m)
      }
      promise.resolve(arr)
    } catch (e: Throwable) {
      promise.resolve(com.facebook.react.bridge.Arguments.createArray())
    }
  }

  /** Datei mit einer bestimmten App öffnen (gewählter Player); nur lesend. */
  @ReactMethod
  fun openFileWith(path: String, pkg: String, promise: Promise) {
    val f = regularFile(path) ?: return promise.reject("open", "Nur Dateien lassen sich öffnen.")
    if (pkg == ctx.packageName || !pkg.matches(Regex("[A-Za-z0-9_.]{1,200}"))) return promise.reject("open", "Ungültige App.")
    try {
      val intent = Intent(Intent.ACTION_VIEW)
        .setDataAndType(contentUri(f), mimeOf(f))
        .setPackage(pkg)
        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
      ctx.startActivity(intent)
      promise.resolve(true)
    } catch (e: Throwable) {
      promise.reject("open", "Die gewählte App ist nicht mehr verfügbar.")
    }
  }

  /** Öffnet eine Datei mit der passenden App (Android fragt ggf. nach der App). */
  @ReactMethod
  fun openFile(path: String, promise: Promise) {
    val f = regularFile(path) ?: return promise.reject("open", "Nur Dateien lassen sich öffnen.")
    try {
      val intent = Intent(Intent.ACTION_VIEW)
        .setDataAndType(contentUri(f), mimeOf(f))
        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
      ctx.startActivity(intent)
      promise.resolve(null)
    } catch (e: android.content.ActivityNotFoundException) {
      promise.reject("noapp", "Keine App zum Öffnen dieses Dateityps installiert.")
    } catch (e: Throwable) {
      promise.reject("open", e.message ?: e.toString())
    }
  }

  /** Teilt Dateien über das Android-Teilen-Menü (nur lesend für die gewählte App). */
  @ReactMethod
  fun shareFiles(paths: com.facebook.react.bridge.ReadableArray, promise: Promise) {
    try {
      val files = (0 until paths.size()).mapNotNull { paths.getString(it)?.let(::regularFile) }
      if (files.isEmpty()) return promise.reject("share", "Nur Dateien lassen sich teilen.")
      val uris = ArrayList(files.map(::contentUri))
      val intent = if (uris.size == 1) {
        Intent(Intent.ACTION_SEND).setType(mimeOf(files[0])).putExtra(Intent.EXTRA_STREAM, uris[0])
      } else {
        Intent(Intent.ACTION_SEND_MULTIPLE).setType("*/*").putParcelableArrayListExtra(Intent.EXTRA_STREAM, uris)
      }
      intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
      ctx.startActivity(Intent.createChooser(intent, null).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
      promise.resolve(null)
    } catch (e: Throwable) {
      promise.reject("share", e.message ?: e.toString())
    }
  }

  /** Belegter und gesamter Platz des gemeinsamen Speichers (Bytes). */
  @ReactMethod
  fun storageInfo(promise: Promise) {
    val st = android.os.StatFs(Environment.getExternalStorageDirectory().absolutePath)
    val map = com.facebook.react.bridge.Arguments.createMap()
    map.putDouble("total", st.totalBytes.toDouble())
    map.putDouble("free", st.availableBytes.toDouble())
    promise.resolve(map)
  }

  /** Schnelles Vorschaubild (Android-eigene Erzeugung, Cache). Pfad zur JPEG-Datei oder null. */
  @ReactMethod
  fun thumbnail(path: String, edge: Double, promise: Promise) {
    scope.launch {
      try {
        promise.resolve(Thumbnails.get(ctx.applicationContext, path, edge.toInt().coerceIn(64, 1024)))
      } catch (e: Throwable) {
        promise.resolve(null)
      }
    }
  }

  /** Texterkennung (offline, Deutsch + Englisch) in einem Bild. Text oder null. */
  @ReactMethod
  fun ocrImage(path: String, promise: Promise) {
    scope.launch {
      try {
        promise.resolve(Ocr.recognize(ctx.applicationContext, path))
      } catch (e: Throwable) {
        promise.resolve(null)
      }
    }
  }

  /** Texterkennung auf einer PDF-Seite (für eingescannte Seiten ohne Textschicht). */
  @ReactMethod
  fun ocrPdfPage(path: String, page: Double, promise: Promise) {
    scope.launch {
      try {
        val img = PdfPages.page(ctx.applicationContext, path, page.toInt(), 2400)
        promise.resolve(img?.let { Ocr.recognize(ctx.applicationContext, it) })
      } catch (e: Throwable) {
        promise.resolve(null)
      }
    }
  }

  /** PDF: Seitenzahl und Seitenverhältnisse (Höhe/Breite) oder null, wenn nicht lesbar. */
  @ReactMethod
  fun pdfInfo(path: String, promise: Promise) {
    scope.launch {
      try {
        val info = PdfPages.info(path) ?: return@launch promise.resolve(null)
        val map = com.facebook.react.bridge.Arguments.createMap()
        map.putInt("pages", info.first)
        val arr = com.facebook.react.bridge.Arguments.createArray()
        info.second.forEach { arr.pushDouble(it) }
        map.putArray("ratios", arr)
        promise.resolve(map)
      } catch (e: Throwable) {
        promise.resolve(null)
      }
    }
  }

  /** Scharfer Ausschnitt eines Fotos beim Zoomen (x, y, w, h relativ 0…1; Breite in Pixeln). */
  @ReactMethod
  fun zoomImage(path: String, x: Double, y: Double, w: Double, h: Double, outW: Double, promise: Promise) {
    scope.launch {
      try {
        promise.resolve(ZoomTiles.image(ctx.applicationContext, path, x, y, w, h, outW.toInt()))
      } catch (e: Throwable) {
        promise.resolve(null)
      }
    }
  }

  /** Scharfer Ausschnitt einer PDF-Seite beim Zoomen (x, y, w, h relativ zur Seite). */
  @ReactMethod
  fun pdfRegion(path: String, index: Double, x: Double, y: Double, w: Double, h: Double, outW: Double, promise: Promise) {
    scope.launch {
      try {
        promise.resolve(PdfPages.region(ctx.applicationContext, path, index.toInt(), x, y, w, h, outW.toInt()))
      } catch (e: Throwable) {
        promise.resolve(null)
      }
    }
  }

  /** PDF: Seite als PNG (Pfad) in der gewünschten Breite. */
  @ReactMethod
  fun pdfPage(path: String, index: Double, width: Double, promise: Promise) {
    scope.launch {
      try {
        promise.resolve(PdfPages.page(ctx.applicationContext, path, index.toInt(), width.toInt()))
      } catch (e: Throwable) {
        promise.resolve(null)
      }
    }
  }

  /**
   * „Öffnen mit Snap“ / „Ordner öffnen“ abholen (einmalig): `{ kind: 'file'|'dir'|'unsupported',
   * path }` oder null. Neues meldet das Ereignis `snap-open`.
   */
  @ReactMethod
  fun takeOpen(promise: Promise) {
    ExternalOpen.listener = {
      try {
        if (ctx.hasActiveReactInstance()) ctx.emitDeviceEvent("snap-open", "1")
      } catch (_: Throwable) {}
    }
    scope.launch {
      try {
        val r = ExternalOpen.take(ctx.applicationContext) ?: return@launch promise.resolve(null)
        val map = com.facebook.react.bridge.Arguments.createMap()
        map.putString("kind", r.kind)
        if (r.path != null) map.putString("path", r.path) else map.putNull("path")
        promise.resolve(map)
      } catch (e: Throwable) {
        promise.resolve(null)
      }
    }
  }

  /** Dateiauswahl: gewünschte Arten und ob mehrere erlaubt sind (null außerhalb der Auswahl). */
  @ReactMethod
  fun pickRequest(promise: Promise) {
    val act = ctx.currentActivity as? PickerActivity ?: return promise.resolve(null)
    val map = com.facebook.react.bridge.Arguments.createMap()
    val arr = com.facebook.react.bridge.Arguments.createArray()
    act.mimes.forEach { arr.pushString(it) }
    map.putArray("mimes", arr)
    map.putBoolean("multiple", act.multiple)
    promise.resolve(map)
  }

  /** Dateiauswahl abschließen: geprüfte Dateien an die aufrufende App (nur lesend). */
  @ReactMethod
  fun pickFinish(paths: com.facebook.react.bridge.ReadableArray, promise: Promise) {
    val act = ctx.currentActivity as? PickerActivity ?: return promise.reject("pick", "Keine Dateiauswahl offen.")
    val root = ExternalOpen.storageRoot()
    val own = ExternalOpen.ownDirs(ctx.applicationContext)
    val uris = mutableListOf<Uri>()
    val n = if (act.multiple) minOf(paths.size(), 500) else minOf(paths.size(), 1)
    for (i in 0 until n) {
      val p = paths.getString(i) ?: continue
      val real = uniffi.snap_ffi.checkSharedPath(p, false, root, own)
        ?: return promise.reject("pick", "Diese Datei kann Snap nicht herausgeben.")
      val f = java.io.File(real)
      if (!act.accepts(mimeOf(f))) return promise.reject("pick", "Diese Art von Datei ist hier nicht gefragt.")
      uris.add(contentUri(f))
    }
    if (uris.isEmpty()) return promise.reject("pick", "Keine Datei gewählt.")
    act.runOnUiThread { act.deliver(uris) }
    promise.resolve(uris.size)
  }

  /** Dateiauswahl ohne Ergebnis schließen. */
  @ReactMethod
  fun pickCancel() {
    val act = ctx.currentActivity as? PickerActivity ?: return
    act.runOnUiThread { act.cancel() }
  }

  /** Art einer Datei (für die Auswahl: nur Passendes zeigen). */
  @ReactMethod
  fun mimeType(path: String, promise: Promise) {
    promise.resolve(mimeOf(java.io.File(path)))
  }

  /**
   * Aus dem „Teilen“-Menü empfangene Inhalte abholen (einmalig): `{ files, text }` oder null.
   * Neu Geteiltes meldet das Ereignis `snap-share`.
   */
  @ReactMethod
  fun takeShare(promise: Promise) {
    ShareInbox.listener = {
      try {
        if (ctx.hasActiveReactInstance()) ctx.emitDeviceEvent("snap-share", "1")
      } catch (_: Throwable) {}
    }
    scope.launch {
      try {
        val r = ShareInbox.take(ctx.applicationContext) ?: return@launch promise.resolve(null)
        val map = com.facebook.react.bridge.Arguments.createMap()
        val arr = com.facebook.react.bridge.Arguments.createArray()
        r.first.forEach { arr.pushString(it) }
        map.putArray("files", arr)
        if (r.second != null) map.putString("text", r.second) else map.putNull("text")
        promise.resolve(map)
      } catch (e: Throwable) {
        promise.resolve(null)
      }
    }
  }

  /**
   * App-Infos aus einer APK (ohne sie zu installieren): Name, Paket, Version, installierte Version,
   * Symbol (PNG im Cache). null, wenn keine gültige APK.
   */
  @ReactMethod
  fun apkInfo(path: String, promise: Promise) {
    val f = regularFile(path) ?: return promise.resolve(null)
    scope.launch {
      // App-Pakete (mehrere APKs): Infos aus der Haupt-APK, die kurz in den Cache kopiert wird
      var temp: java.io.File? = null
      try {
        var splits = 1
        var obb = false
        val apkFile = if (ApkBundles.BUNDLE.containsMatchIn(f.name)) {
          java.util.zip.ZipFile(f).use { zip ->
            val b = ApkBundles.inspect(zip) ?: return@launch promise.resolve(null)
            splits = b.apks.size
            obb = b.obb
            ApkBundles.extractBase(zip, b, java.io.File(ctx.cacheDir, "apkbase")).also { temp = it }
          }
        } else {
          f
        }
        val pm = ctx.packageManager
        @Suppress("DEPRECATION")
        val info = pm.getPackageArchiveInfo(apkFile.absolutePath, 0) ?: return@launch promise.resolve(null)
        val app = info.applicationInfo ?: return@launch promise.resolve(null)
        app.sourceDir = apkFile.absolutePath
        app.publicSourceDir = apkFile.absolutePath
        val map = com.facebook.react.bridge.Arguments.createMap()
        map.putInt("splits", splits)
        map.putBoolean("obb", obb)
        map.putString("label", app.loadLabel(pm).toString().take(100))
        map.putString("package", info.packageName)
        map.putString("version", info.versionName ?: "")
        @Suppress("DEPRECATION")
        val code = if (Build.VERSION.SDK_INT >= 28) info.longVersionCode else info.versionCode.toLong()
        map.putDouble("versionCode", code.toDouble())
        val installed = try {
          @Suppress("DEPRECATION")
          pm.getPackageInfo(info.packageName, 0)
        } catch (_: android.content.pm.PackageManager.NameNotFoundException) {
          null
        }
        if (installed != null) {
          map.putString("installedVersion", installed.versionName ?: "")
          @Suppress("DEPRECATION")
          val ic = if (Build.VERSION.SDK_INT >= 28) installed.longVersionCode else installed.versionCode.toLong()
          map.putDouble("installedCode", ic.toDouble())
        }
        map.putBoolean("self", info.packageName == ctx.packageName)
        try {
          val d = app.loadIcon(pm)
          val bmp = android.graphics.Bitmap.createBitmap(128, 128, android.graphics.Bitmap.Config.ARGB_8888)
          val c = android.graphics.Canvas(bmp)
          d.setBounds(0, 0, 128, 128)
          d.draw(c)
          val dir = java.io.File(ctx.cacheDir, "apkicons").apply { mkdirs() }
          val out = java.io.File(dir, "${info.packageName.filter { it.isLetterOrDigit() || it == '.' }}-$code.png")
          out.outputStream().use { bmp.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it) }
          bmp.recycle()
          map.putString("icon", out.absolutePath)
        } catch (_: Throwable) {}
        promise.resolve(map)
      } catch (e: Throwable) {
        promise.resolve(null)
      } finally {
        temp?.delete()
      }
    }
  }

  /**
   * APK an den Installer des Systems übergeben. Fehlt die Erlaubnis „Unbekannte Apps
   * installieren“, öffnet sich zuerst diese Einstellung (Ergebnis `"permission"`).
   */
  @ReactMethod
  fun installApk(path: String, promise: Promise) {
    val f = regularFile(path) ?: return promise.reject("apk", "Nur Dateien lassen sich installieren.")
    val bundle = ApkBundles.BUNDLE.containsMatchIn(f.name)
    if (!bundle && !f.name.endsWith(".apk", ignoreCase = true)) return promise.reject("apk", "Keine APK-Datei.")
    try {
      if (Build.VERSION.SDK_INT >= 26 && !ctx.packageManager.canRequestPackageInstalls()) {
        ctx.startActivity(
          Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${ctx.packageName}"))
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
        )
        return promise.resolve("permission")
      }
      if (bundle) {
        // Mehrere APKs: Installer-Sitzung; das Versprechen endet mit dem Ergebnis
        scope.launch {
          ApkBundles.install(ctx.applicationContext, f) { r ->
            when (r) {
              null -> promise.resolve("installed")
              "aborted" -> promise.resolve("aborted")
              else -> promise.reject("apk", r)
            }
          }
        }
        return
      }
      val intent = Intent(Intent.ACTION_VIEW)
        .setDataAndType(contentUri(f), "application/vnd.android.package-archive")
        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
      ctx.startActivity(intent)
      promise.resolve("started")
    } catch (e: Throwable) {
      promise.reject("apk", e.message ?: e.toString())
    }
  }

  /** Link mit der Standard-App öffnen – nur http/https (nie intent:, file:, javascript: …). */
  @ReactMethod
  fun openLink(url: String, promise: Promise) {
    val u = try { Uri.parse(url) } catch (e: Throwable) { null }
    if (u == null || (u.scheme != "https" && u.scheme != "http") || u.host.isNullOrEmpty() || url.length > 4096) {
      return promise.reject("link", "Nur Web-Links lassen sich öffnen.")
    }
    try {
      ctx.startActivity(Intent(Intent.ACTION_VIEW, u).addCategory(Intent.CATEGORY_BROWSABLE).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
      promise.resolve(null)
    } catch (e: android.content.ActivityNotFoundException) {
      promise.reject("noapp", "Keine App für diesen Link installiert.")
    } catch (e: Throwable) {
      promise.reject("link", e.message ?: e.toString())
    }
  }

  /** PDF: Textschicht vorhanden (Android 15, oder 11–14 mit Systemupdate)? */
  @ReactMethod(isBlockingSynchronousMethod = true)
  fun pdfTextSupported(): Boolean = PdfPages.textSupported()

  /** PDF: Hat Seite `index` eine Textschicht (eingescannte Seiten nicht)? */
  @ReactMethod
  fun pdfHasText(path: String, index: Double, promise: Promise) {
    scope.launch {
      try {
        promise.resolve(PdfPages.hasText(path, index.toInt()))
      } catch (e: Throwable) {
        promise.resolve(false)
      }
    }
  }

  /** PDF: Text zwischen zwei normierten Punkten (gleiche Punkte = Wort). `{ text, rects }` oder null. */
  @ReactMethod
  fun pdfSelect(path: String, index: Double, x1: Double, y1: Double, x2: Double, y2: Double, promise: Promise) {
    scope.launch {
      try {
        val r = PdfPages.select(path, index.toInt(), x1, y1, x2, y2) ?: return@launch promise.resolve(null)
        val map = com.facebook.react.bridge.Arguments.createMap()
        map.putString("text", r.first)
        val arr = com.facebook.react.bridge.Arguments.createArray()
        r.second.forEach { q ->
          val a = com.facebook.react.bridge.Arguments.createArray()
          q.forEach { a.pushDouble(it) }
          arr.pushArray(a)
        }
        map.putArray("rects", arr)
        promise.resolve(map)
      } catch (e: Throwable) {
        promise.resolve(null)
      }
    }
  }

  /** Text in die Zwischenablage (höchstens 100 000 Zeichen). */
  @ReactMethod
  fun copyText(text: String, promise: Promise) {
    try {
      val cm = ctx.getSystemService(android.content.Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager
      val clip = android.content.ClipData.newPlainText("Snap", text.take(100_000))
      cm.setPrimaryClip(clip)
      promise.resolve(null)
    } catch (e: Throwable) {
      promise.reject("copy", e.message ?: e.toString())
    }
  }

  /**
   * Liest eine Textdatei für die Anzeige (höchstens `maxBytes`, UTF-8; ungültige Bytes werden
   * ersetzt). Ergebnis: `{ text, truncated }`.
   */
  @ReactMethod
  fun readText(path: String, maxBytes: Double, promise: Promise) {
    val f = regularFile(path) ?: return promise.reject("read", "Nur Dateien lassen sich anzeigen.")
    scope.launch {
      try {
        val limit = maxBytes.toLong().coerceIn(1024, 8L * 1024 * 1024)
        val buf = ByteArray(minOf(limit, f.length()).toInt())
        var n = 0
        f.inputStream().use { input ->
          while (n < buf.size) {
            val r = input.read(buf, n, buf.size - n)
            if (r < 0) break
            n += r
          }
        }
        // Nicht mitten in einem UTF-8-Zeichen abschneiden
        var end = n
        if (f.length() > n) {
          while (end > 0 && (buf[end - 1].toInt() and 0xC0) == 0x80) end--
          if (end > 0 && (buf[end - 1].toInt() and 0x80) != 0) end--
        }
        val map = com.facebook.react.bridge.Arguments.createMap()
        map.putString("text", String(buf, 0, end, Charsets.UTF_8))
        map.putBoolean("truncated", f.length() > n)
        promise.resolve(map)
      } catch (e: Throwable) {
        promise.reject("read", e.message ?: e.toString())
      }
    }
  }

  /** Ordner im App-Cache für Bilder aus Word-Dateien (wird mit dem Cache begrenzt). */
  @ReactMethod
  fun docxImageDir(promise: Promise) {
    val dir = java.io.File(ctx.cacheDir, "docx").apply { mkdirs() }
    promise.resolve(dir.absolutePath)
  }

  /** Schrift registrieren; Ergebnis: Name der eigenen Schrift oder null (Inconsolata). */
  @ReactMethod
  fun applyFont(family: String, promise: Promise) {
    try {
      // Nur eigene, harmlose Namen zulassen
      val name = if (Regex("^SnapFont(-\\d{1,6})?$").matches(family)) family else Fonts.FAMILY
      Fonts.apply(ctx.applicationContext, name)
      promise.resolve(Fonts.customName(ctx.applicationContext))
    } catch (e: Throwable) {
      promise.resolve(null)
    }
  }

  /** Eigene Schrift aus einer Datei (z. B. aus dem Dateibrowser von Snap). */
  @ReactMethod
  fun setFontFromFile(path: String, promise: Promise) {
    val f = regularFile(path) ?: return promise.reject("font", "Nur Dateien lassen sich verwenden.")
    scope.launch {
      try {
        f.inputStream().use { Fonts.import(ctx.applicationContext, it, f.name) }
        promise.resolve(Fonts.customName(ctx.applicationContext))
      } catch (e: Throwable) {
        promise.reject("font", e.message ?: "Diese Schrift lässt sich nicht verwenden.")
      }
    }
  }

  private val FONT_REQUEST = 4711
  private val SCAN_REQUEST = 4712
  private var scanPromise: com.facebook.react.bridge.Promise? = null
  private var scanFile: java.io.File? = null

  private val scanCapture = object : com.facebook.react.bridge.BaseActivityEventListener() {
    override fun onActivityResult(activity: android.app.Activity, requestCode: Int, resultCode: Int, data: Intent?) {
      if (requestCode != SCAN_REQUEST) return
      val p = scanPromise ?: return
      scanPromise = null
      val file = scanFile
      scanFile = null
      if (resultCode != android.app.Activity.RESULT_OK || file == null || !file.exists() || file.length() == 0L) {
        file?.delete()
        return p.resolve(null)
      }
      p.resolve(file.absolutePath)
    }
  }

  private var fontPromise: Promise? = null
  private val fontPicker = object : com.facebook.react.bridge.BaseActivityEventListener() {
    override fun onActivityResult(activity: android.app.Activity, requestCode: Int, resultCode: Int, data: Intent?) {
      if (requestCode != FONT_REQUEST) return
      val p = fontPromise ?: return
      fontPromise = null
      val uri = data?.data
      if (resultCode != android.app.Activity.RESULT_OK || uri == null) return p.resolve(null)
      scope.launch {
        try {
          val name = ctx.contentResolver.query(uri, arrayOf(android.provider.OpenableColumns.DISPLAY_NAME), null, null, null)
            ?.use { c -> if (c.moveToFirst()) c.getString(0) else null } ?: "Eigene Schrift"
          val input = ctx.contentResolver.openInputStream(uri) ?: throw IllegalArgumentException("Datei nicht lesbar.")
          input.use { Fonts.import(ctx.applicationContext, it, name) }
          p.resolve(Fonts.customName(ctx.applicationContext))
        } catch (e: Throwable) {
          p.reject("font", e.message ?: "Diese Schrift lässt sich nicht verwenden.")
        }
      }
    }
  }

  /** Systemdialog „Datei auswählen“ für eine TTF/OTF-Schrift (ohne Google-Dienste). */
  /** Datei (z. B. gescanntes JPEG) als Base64 lesen – für die PDF-Erzeugung mit pdf-lib. */
  @ReactMethod
  fun readBase64(path: String, maxBytes: Double, promise: Promise) {
    scope.launch {
      try {
        val f = java.io.File(path)
        val limit = maxBytes.toLong().coerceIn(1, 40L * 1024 * 1024)
        if (f.length() > limit) throw IllegalArgumentException("Datei zu groß.")
        val bytes = f.readBytes()
        promise.resolve(android.util.Base64.encodeToString(bytes, android.util.Base64.NO_WRAP))
      } catch (e: Throwable) {
        promise.reject("read", e.message ?: "Datei nicht lesbar.")
      }
    }
  }

  /** Eine Seite mit der System-Kamera aufnehmen (ACTION_IMAGE_CAPTURE – keine Google-Dienste,
   *  keine Kamera-Bibliothek). Das Ergebnis-JPEG liegt im App-Cache (scan/); Pfad oder null. */
  @ReactMethod
  fun scanCapture(promise: Promise) {
    val activity = ctx.currentActivity ?: return promise.reject("scan", "App ist nicht im Vordergrund.")
    if (scanPromise != null) return promise.reject("scan", "Aufnahme läuft bereits.")
    try {
      val dir = java.io.File(ctx.cacheDir, "scan").apply { mkdirs() }
      val file = java.io.File(dir, "scan-${System.currentTimeMillis()}.jpg")
      val uri = contentUri(file)
      val intent = Intent(android.provider.MediaStore.ACTION_IMAGE_CAPTURE)
        .putExtra(android.provider.MediaStore.EXTRA_OUTPUT, uri)
        .addFlags(Intent.FLAG_GRANT_WRITE_URI_PERMISSION or Intent.FLAG_GRANT_READ_URI_PERMISSION)
      if (intent.resolveActivity(ctx.packageManager) == null) {
        return promise.reject("scan", "Keine Kamera-App gefunden.")
      }
      scanPromise = promise
      scanFile = file
      ctx.removeActivityEventListener(scanCapture)
      ctx.addActivityEventListener(scanCapture)
      activity.startActivityForResult(intent, SCAN_REQUEST)
    } catch (e: Throwable) {
      scanPromise = null
      scanFile = null
      promise.reject("scan", e.message ?: e.toString())
    }
  }

  @ReactMethod
  fun pickFont(promise: Promise) {
    val activity = ctx.currentActivity ?: return promise.reject("font", "App ist nicht im Vordergrund.")
    if (fontPromise != null) return promise.reject("font", "Auswahl läuft bereits.")
    fontPromise = promise
    ctx.removeActivityEventListener(fontPicker)
    ctx.addActivityEventListener(fontPicker)
    val intent = Intent(Intent.ACTION_OPEN_DOCUMENT)
      .addCategory(Intent.CATEGORY_OPENABLE)
      .setType("*/*")
      .putExtra(Intent.EXTRA_MIME_TYPES, arrayOf("font/ttf", "font/otf", "font/sfnt", "application/x-font-ttf", "application/x-font-otf", "application/font-sfnt", "application/octet-stream"))
    try {
      activity.startActivityForResult(intent, FONT_REQUEST)
    } catch (e: Throwable) {
      fontPromise = null
      promise.reject("font", e.message ?: e.toString())
    }
  }

  /** Zurück zur Standardschrift Inconsolata. */
  @ReactMethod
  fun resetFont(promise: Promise) {
    Fonts.reset(ctx.applicationContext)
    promise.resolve(null)
  }

  /** Bildbearbeitung: Vorschau (Pfad zur JPEG im Cache). `withCrop` = Zuschnitt schon anwenden. */
  @ReactMethod
  fun editPreview(path: String, params: String, edge: Double, withCrop: Boolean, promise: Promise) {
    scope.launch {
      try {
        promise.resolve(ImageEdit.preview(ctx.applicationContext, path, params, edge.toInt(), withCrop))
      } catch (e: Throwable) {
        promise.reject("edit", e.message ?: "Bild lässt sich nicht bearbeiten.")
      }
    }
  }

  /** Bildbearbeitung speichern: `copy` (neue Datei daneben) oder `temp` (für „Original ersetzen“). */
  @ReactMethod
  fun editSave(path: String, params: String, mode: String, promise: Promise) {
    scope.launch {
      try {
        promise.resolve(ImageEdit.save(path, params, if (mode == "temp") "temp" else "copy"))
      } catch (e: Throwable) {
        promise.reject("edit", e.message ?: "Speichern fehlgeschlagen.")
      }
    }
  }

  /** Video: Dauer, Größe, Ausrichtung, Tonspur (JSON). */
  @androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)
  @ReactMethod
  fun videoInfo(path: String, promise: Promise) {
    scope.launch {
      try {
        promise.resolve(VideoEdit.info(path))
      } catch (e: Throwable) {
        promise.reject("video", e.message ?: "Video nicht lesbar.")
      }
    }
  }

  /** Video: Einzelbilder für die Zeitleiste (JSON-Liste von Pfaden). */
  @androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)
  @ReactMethod
  fun videoFrames(path: String, count: Double, edge: Double, promise: Promise) {
    scope.launch {
      try {
        promise.resolve(VideoEdit.frames(ctx.applicationContext, path, count.toInt(), edge.toInt()))
      } catch (e: Throwable) {
        promise.reject("video", e.message ?: "Video nicht lesbar.")
      }
    }
  }

  /** Video exportieren: `copy` (neue Datei daneben) oder `temp` (für „Original ersetzen“). */
  @androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)
  @ReactMethod
  fun videoSave(path: String, params: String, mode: String, promise: Promise) {
    scope.launch {
      try {
        promise.resolve(VideoEdit.save(ctx.applicationContext, path, params, if (mode == "temp") "temp" else "copy"))
      } catch (e: Throwable) {
        promise.reject("video", e.message ?: "Speichern fehlgeschlagen.")
      }
    }
  }

  @androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)
  @ReactMethod
  fun videoProgress(promise: Promise) {
    VideoEdit.progress { promise.resolve(it) }
  }

  @androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)
  @ReactMethod
  fun videoCancel() {
    VideoEdit.cancel()
  }

  /** Cache-Ordner der App (für geöffnete Dateien anderer Geräte). */
  @ReactMethod
  fun cacheDir(promise: Promise) {
    promise.resolve(ctx.cacheDir.absolutePath)
  }

  /**
   * Schreibt Base64-Bytes als Datei in den Cache-Ordner `rechnungen` und gibt den Pfad zurück.
   * Der Name wird auf einen sicheren Dateinamen beschränkt (keine Pfadbestandteile), damit
   * von der Oberfläche kein Schreiben außerhalb des Ordners möglich ist.
   */
  @ReactMethod
  fun writeCacheFile(name: String, base64: String, promise: Promise) {
    try {
      var safe = name.filter { it.isLetterOrDigit() || it == '.' || it == '-' || it == '_' }
      if (safe.isEmpty() || safe == "." || safe == "..") {
        safe = "datei"
      }
      val dir = java.io.File(ctx.cacheDir, "rechnungen").apply { mkdirs() }
      val file = java.io.File(dir, safe)
      file.writeBytes(android.util.Base64.decode(base64, android.util.Base64.DEFAULT))
      promise.resolve(file.absolutePath)
    } catch (e: Exception) {
      promise.reject("write", e.message ?: "Schreiben fehlgeschlagen.")
    }
  }

  /** Text der Zwischenablage (nur im Vordergrund möglich; sonst null). */
  @ReactMethod
  fun readClipboard(promise: Promise) {
    try {
      val cm = ctx.getSystemService(android.content.Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager
      val item = cm.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)
      promise.resolve(item?.coerceToText(ctx)?.toString()?.take(64 * 1024))
    } catch (e: Throwable) {
      promise.resolve(null)
    }
  }

  /** Zwischengespeicherte Dateien anderer Geräte löschen (nach dem Entkoppeln). */
  @ReactMethod
  fun clearRemoteCache(promise: Promise) {
    scope.launch {
      java.io.File(ctx.cacheDir, "remote").deleteRecursively()
      promise.resolve(null)
    }
  }

  /** Drucken über den Druckdialog des Systems (PDF unverändert, Bilder eingepasst). */
  @ReactMethod
  fun printFile(path: String, promise: Promise) {
    val f = regularFile(path) ?: return promise.reject("print", "Nur Dateien lassen sich drucken.")
    val activity = ctx.currentActivity ?: return promise.reject("print", "App ist nicht im Vordergrund.")
    activity.runOnUiThread {
      try {
        Printing.print(activity, f)
        promise.resolve(null)
      } catch (e: Throwable) {
        promise.reject("print", e.message ?: e.toString())
      }
    }
  }

  /** Kurze Vibration über das System (ohne Berechtigung): `select` beim Markieren, `tick` beim Erweitern. */
  @ReactMethod
  fun haptic(kind: String) {
    val view = ctx.currentActivity?.window?.decorView ?: return
    val c = when (kind) {
      "tick" -> android.view.HapticFeedbackConstants.CLOCK_TICK
      "confirm" -> if (Build.VERSION.SDK_INT >= 30) android.view.HapticFeedbackConstants.CONFIRM else android.view.HapticFeedbackConstants.VIRTUAL_KEY
      else -> android.view.HapticFeedbackConstants.LONG_PRESS
    }
    view.post { view.performHapticFeedback(c) }
  }

  /** Hat die App Zugriff auf alle Dateien (MANAGE_EXTERNAL_STORAGE)? */
  @ReactMethod
  fun hasAllFilesAccess(promise: Promise) {
    promise.resolve(Build.VERSION.SDK_INT < Build.VERSION_CODES.R || Environment.isExternalStorageManager())
  }

  /** Öffnet die Systemseite, auf der der Nutzer „Zugriff auf alle Dateien“ erlaubt. */
  @ReactMethod
  fun requestAllFilesAccess() {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return
    val intent = Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:${ctx.packageName}"))
    intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    try {
      ctx.startActivity(intent)
    } catch (_: Exception) {
      ctx.startActivity(Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }
  }

  /** Gemeinsamer Speicher (z. B. /storage/emulated/0). */
  @ReactMethod
  fun storageRoot(promise: Promise) {
    promise.resolve(Environment.getExternalStorageDirectory().absolutePath)
  }

  /** App-Einstellungen der Oberfläche (Sprache, Material You) – nur Text, lokal. */
  @ReactMethod
  fun getPref(key: String, promise: Promise) {
    promise.resolve(ctx.getSharedPreferences("snap-ui", 0).getString(key.take(64), null))
  }

  @ReactMethod
  fun setPref(key: String, value: String) {
    ctx.getSharedPreferences("snap-ui", 0).edit().putString(key.take(64), value.take(256)).apply()
  }

  /** Android-Version (für Material You ab Android 12). */
  @ReactMethod
  fun sdkInt(promise: Promise) {
    promise.resolve(Build.VERSION.SDK_INT)
  }

  // Für NativeEventEmitter erforderlich (keine Logik nötig).
  @ReactMethod fun addListener(@Suppress("UNUSED_PARAMETER") eventName: String) {}
  @ReactMethod fun removeListeners(@Suppress("UNUSED_PARAMETER") count: Double) {}
}

/** Der Kern lebt so lange wie der App-Prozess – auch für Hintergrundarbeit (WorkManager). */
object CoreHolder {
  @Volatile private var core: SnapCore? = null
  @Volatile private var listener: ((String) -> Unit)? = null
  private var subscribed = false

  private fun dataDir(context: android.content.Context) = context.filesDir.absolutePath + "/snap"

  private fun startMarker(context: android.content.Context) = java.io.File(context.filesDir, "snap-starting")

  /** Java-/Kotlin-Abstürze ebenfalls ins crash.log schreiben (danach normal weiter). */
  fun installCrashHandler(context: android.content.Context) {
    val previous = Thread.getDefaultUncaughtExceptionHandler()
    Thread.setDefaultUncaughtExceptionHandler { thread, e ->
      try {
        val dir = java.io.File(dataDir(context)).apply { mkdirs() }
        java.io.File(dir, "crash.log").appendText(
          "[${System.currentTimeMillis() / 1000}] Thread ${thread.name}: ${android.util.Log.getStackTraceString(e).take(6000)}\n",
        )
      } catch (_: Throwable) {
      }
      previous?.uncaughtException(thread, e)
    }
  }

  fun takeCrashReport(context: android.content.Context): String? {
    System.loadLibrary("snap_ffi")
    val parts = mutableListOf<String>()
    val marker = startMarker(context)
    if (marker.exists()) {
      parts += "Der Snap-Kern wurde beim letzten Start unerwartet beendet."
      marker.delete()
    }
    uniffi.snap_ffi.takeCrashLog(dataDir(context))?.let { parts += it }
    return if (parts.isEmpty()) null else parts.joinToString("\n\n")
  }

  @Synchronized
  fun get(context: android.content.Context): SnapCore {
    core?.let { return it }
    System.loadLibrary("snap_ffi")
    val storage = Environment.getExternalStorageDirectory().absolutePath
    // Marker: existiert er beim nächsten Start noch, ist der Prozess beim Starten gestorben.
    val marker = startMarker(context)
    marker.writeText(System.currentTimeMillis().toString())
    val c = SnapCore.start(
      CoreOptions(
        dataDir = dataDir(context),
        storageRoot = storage,
        deviceName = "${Build.MANUFACTURER} ${Build.MODEL}".trim(),
      ),
    )
    marker.delete()
    core = c
    return c
  }

  private val extra = java.util.concurrent.ConcurrentHashMap<String, (String) -> Unit>()

  /** Ein Abonnement pro Prozess; der jeweils aktuelle Empfänger bekommt die Ereignisse. */
  @Synchronized
  fun listen(onEvent: (String) -> Unit) {
    listener = onEvent
    subscribe()
  }

  /** Weitere Empfänger (z. B. der Drop-Dienst im Hintergrund), unabhängig von der Oberfläche. */
  @Synchronized
  fun addListener(key: String, onEvent: (String) -> Unit) {
    extra[key] = onEvent
    subscribe()
  }

  fun removeListener(key: String) {
    extra.remove(key)
  }

  private fun subscribe() {
    if (subscribed) return
    val c = core ?: return
    c.subscribe(object : EventListener {
      override fun onEvent(json: String) {
        try {
          listener?.invoke(json)
        } catch (e: Throwable) {
          android.util.Log.w("Snap", "Ereignis-Empfänger: ${e.message}")
        }
        for (l in extra.values) {
          try {
            l(json)
          } catch (e: Throwable) {
            android.util.Log.w("Snap", "Ereignis-Empfänger: ${e.message}")
          }
        }
      }
    })
    subscribed = true
  }

}
