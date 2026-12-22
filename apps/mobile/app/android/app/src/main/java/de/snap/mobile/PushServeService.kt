package de.snap.mobile

import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.Environment
import android.os.IBinder
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/**
 * Nach einer Push-Weck-Nachricht fährt dieser kurze Vordergrunddienst den Snap-Kern hoch
 * ([CoreHolder]) und hält ihn ein paar Minuten erreichbar, damit das weckende Gerät auf die
 * freigegebenen Dateien zugreifen kann. Der Kern bedient dabei wie immer über seine
 * verschlüsselte, über die iroh-Identität geprüfte Verbindung; dieser Dienst hält nur den
 * Prozess am Leben und tut sonst nichts.
 */
class PushServeService : Service() {
  private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

  @Volatile private var until = 0L
  private var loop: Job? = null

  companion object {
    private const val ACTION_WAKE = "de.snap.mobile.push.SERVE_WAKE"
    private const val NOTE = 4200
    private const val WINDOW_MS = 200_000L // ~3 Minuten erreichbar
    private const val TICK_MS = 15_000L

    fun wake(ctx: Context) {
      val i = Intent(ctx, PushServeService::class.java).setAction(ACTION_WAKE)
      try {
        ContextCompat.startForegroundService(ctx, i)
      } catch (e: Throwable) {
        android.util.Log.w("SnapPush", "Weck-Dienst nicht startbar: ${e.message}")
      }
    }
  }

  override fun onBind(intent: Intent?): IBinder? = null

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    DropNotify.install(applicationContext)
    until = System.currentTimeMillis() + WINDOW_MS
    goForeground()
    if (loop == null) loop = scope.launch { run() }
    return START_NOT_STICKY
  }

  private fun goForeground() {
    val open = PendingIntent.getActivity(
      this,
      0,
      Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
      PendingIntent.FLAG_IMMUTABLE,
    )
    val n = NotificationCompat.Builder(this, DropNotify.CH_SERVICE)
      .setSmallIcon(R.mipmap.ic_launcher)
      .setContentTitle(getString(R.string.push_serve_title))
      .setContentText(getString(R.string.push_serve_text))
      .setContentIntent(open)
      .setOngoing(true)
      .setPriority(NotificationCompat.PRIORITY_LOW)
      .build()
    val type = if (Build.VERSION.SDK_INT >= 29) ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE else 0
    ServiceCompat.startForeground(this, NOTE, n, type)
  }

  private suspend fun run() {
    // Ohne Dateizugriff startet der Kern nicht (die App fragt beim ersten Start danach).
    if (Build.VERSION.SDK_INT >= 30 && !Environment.isExternalStorageManager()) {
      finish()
      return
    }
    try {
      CoreHolder.get(applicationContext)
    } catch (e: Throwable) {
      android.util.Log.w("SnapPush", "Kern nicht startbar: ${e.message}")
      finish()
      return
    }
    // Am Leben bleiben, bis das Fenster abläuft; ein erneutes Wecken verlängert `until`.
    while (scope.isActive && System.currentTimeMillis() < until) {
      delay(TICK_MS)
    }
    finish()
  }

  private fun finish() {
    try {
      ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
    } catch (_: Throwable) {}
    stopSelf()
  }

  override fun onDestroy() {
    scope.cancel()
    super.onDestroy()
  }
}
