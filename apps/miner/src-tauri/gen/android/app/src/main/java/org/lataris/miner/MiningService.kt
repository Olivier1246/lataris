package org.lataris.miner

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ServiceInfo
import android.graphics.drawable.Icon
import android.os.BatteryManager
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.IBinder
import android.os.PowerManager

/**
 * The foreground service that mines (docs/ANDROID.md, "Lataris Miner"): its ongoing notification shows the state and
 * the hash rate with a Stop action, so mining goes on with the screen off. Started only by the person's Start (the
 * page, through [MinerPlugin]) or by the app opened with mining left on: no boot receiver, no sticky restart.
 *
 * Everything that touches the native library runs on this service's own thread: starting the miner takes a while.
 * [MiningRules] says when the phone holds the miner; this class reads the phone (charger, battery temperature, the
 * system's thermal status, battery saver), tells the library, and holds a partial wake lock only while the miner works
 * ([MiningRules.wantsWakeLock]: starting, reading headers or mining, and not held by the phone). A core that fails for
 * good ends the service too, after a notification that says so.
 */
class MiningService : Service() {
  companion object {
    const val ACTION_START = "org.lataris.miner.action.START"
    const val ACTION_STOP = "org.lataris.miner.action.STOP"
    private const val CHANNEL = "mining"
    private const val NOTIFICATION_ID = 1
    private const val TICK_MS = 5_000L

    /** Counts this process's service runs from 1; each run's number goes with its calls to the library ([NativeMiner]). */
    private val runs = java.util.concurrent.atomic.AtomicLong(0)

    /** The wake lock times out by itself if the service is ever killed; each tick that finds mining on takes it again. */
    private const val WAKE_LOCK_MS = 10L * 60 * 1000
  }

  /** This run's number: its calls to the library carry it, so a late call of an older service changes nothing. */
  private val run = runs.incrementAndGet()
  private lateinit var worker: HandlerThread
  private lateinit var handler: Handler
  private var wakeLock: PowerManager.WakeLock? = null
  private var started = false
  /** What this run has told the library: nothing yet, so the first check reports even "no reason". */
  private var reason = MiningRules.UNREPORTED
  private var failed = false

  /** Set when the service ends: nothing is posted after it (a tick or a late change on the worker checks it). */
  @Volatile private var gone = false
  private var thermalListener: Any? = null

  private val power get() = getSystemService(Context.POWER_SERVICE) as PowerManager

  private val tick = object : Runnable {
    override fun run() {
      if (gone || failed) return
      evaluate()
      if (NativeMiner.nativeState() == MiningRules.STATE_FAILED) {
        endWithFailure()
        return
      }
      show()
      handler.postDelayed(this, TICK_MS)
    }
  }

  /** The charger, the battery's temperature and battery saver change: look again at once. */
  private val changes = object : BroadcastReceiver() {
    override fun onReceive(context: Context?, intent: Intent?) {
      evaluate()
    }
  }

  override fun onBind(intent: Intent?): IBinder? = null

  override fun onCreate() {
    super.onCreate()
    worker = HandlerThread("lataris-miner").also { it.start() }
    handler = Handler(worker.looper)
  }

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    if (intent?.action == ACTION_STOP) {
      stopByPerson()
      return START_NOT_STICKY
    }
    // Within seconds of startForegroundService: the notification first, the miner after.
    val first = notification(getString(R.string.notification_starting))
    when {
      Build.VERSION.SDK_INT >= 34 -> startForeground(NOTIFICATION_ID, first, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
      Build.VERSION.SDK_INT >= 29 -> startForeground(NOTIFICATION_ID, first, ServiceInfo.FOREGROUND_SERVICE_TYPE_MANIFEST)
      else -> startForeground(NOTIFICATION_ID, first)
    }
    handler.post { begin() }
    // Never sticky: after the system has ended the service, mining starts again only when the person opens the app.
    return START_NOT_STICKY
  }

  /** On the service's thread: watch the phone, start the miner, keep the notification current. */
  private fun begin() {
    if (started || gone) return
    started = true
    val filter = IntentFilter().apply {
      addAction(Intent.ACTION_BATTERY_CHANGED)
      addAction(PowerManager.ACTION_POWER_SAVE_MODE_CHANGED)
    }
    if (Build.VERSION.SDK_INT >= 33) {
      registerReceiver(changes, filter, null, handler, Context.RECEIVER_NOT_EXPORTED)
    } else {
      registerReceiver(changes, filter, null, handler)
    }
    if (Build.VERSION.SDK_INT >= 29) {
      val listener = PowerManager.OnThermalStatusChangedListener { evaluate() }
      thermalListener = listener
      power.addThermalStatusListener({ handler.post(it) }, listener)
    }
    // The phone's word first, so a miner that starts on a hot or uncharged phone starts held.
    evaluate()
    val code = NativeMiner.nativeStart(run)
    if (code != 0) {
      // The page shows why (the library keeps it); the person's choice is turned off so nothing retries by itself.
      endWithFailure()
      return
    }
    tick.run()
  }

  /**
   * The core failed for good (or would not start): the library keeps why for the page, the person's choice is turned
   * off so nothing retries by itself, one notification (not ongoing) says so, and the service ends and lets everything go.
   */
  private fun endWithFailure() {
    failed = true
    NativeMiner.nativeStop(run, true)
    releaseWakeLock()
    if (!gone) showFailure()
    stopForeground(STOP_FOREGROUND_DETACH)
    stopSelf()
  }

  /** Read the phone, tell the library when the reason to wait changes, hold the wake lock while the miner works. */
  private fun evaluate() {
    if (!started || failed || gone) return
    val battery = registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
    val tenths = battery?.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, Int.MIN_VALUE) ?: Int.MIN_VALUE
    val inputs = MiningRules.Inputs(
      chargingOnly = NativeMiner.nativeChargingOnly(),
      charging = (battery?.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) ?: 0) != 0,
      thermalStatus = if (Build.VERSION.SDK_INT >= 29) power.currentThermalStatus else -1,
      batteryC = if (tenths == Int.MIN_VALUE) null else tenths / 10.0,
      batterySaver = power.isPowerSaveMode,
      heldForHeat = reason == MiningRules.HOT,
    )
    val now = MiningRules.pauseReason(inputs)
    if (MiningRules.report(reason, now)) {
      reason = now
      NativeMiner.nativeSetPause(run, now)
    }
    if (MiningRules.wantsWakeLock(reason, NativeMiner.nativeState())) holdWakeLock() else releaseWakeLock()
  }

  private fun holdWakeLock() {
    val lock = wakeLock ?: power.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "LatarisMiner:mining").also {
      it.setReferenceCounted(false)
      wakeLock = it
    }
    lock.acquire(WAKE_LOCK_MS)
  }

  private fun releaseWakeLock() {
    wakeLock?.let { if (it.isHeld) it.release() }
  }

  /** The notification's text for the state the library is in. */
  private fun statusText(): String = when (NativeMiner.nativeState()) {
    2 -> getString(R.string.notification_syncing)
    3 -> getString(R.string.notification_mining, MiningRules.rate(NativeMiner.nativeHashrate(), decimalPoint()))
    4 -> when (reason) {
      MiningRules.HOT -> getString(R.string.notification_paused_hot)
      MiningRules.BATTERY_SAVER -> getString(R.string.notification_paused_battery_saver)
      else -> getString(R.string.notification_paused_not_charging)
    }
    5 -> getString(R.string.notification_error)
    6 -> getString(R.string.notification_clock_wrong)
    else -> getString(R.string.notification_starting)
  }

  private fun decimalPoint(): Char = java.text.DecimalFormatSymbols.getInstance(resources.configuration.locales[0]).decimalSeparator

  private fun show() {
    if (gone) return
    getSystemService(NotificationManager::class.java).notify(NOTIFICATION_ID, notification(statusText()))
  }

  /** The failure stays after the service is gone, so it is a plain notification the person can swipe away. */
  private fun showFailure() {
    getSystemService(NotificationManager::class.java).notify(NOTIFICATION_ID, notification(getString(R.string.notification_error), ongoing = false))
  }

  private fun notification(text: String, ongoing: Boolean = true): Notification {
    val manager = getSystemService(NotificationManager::class.java)
    if (manager.getNotificationChannel(CHANNEL) == null) {
      manager.createNotificationChannel(
        NotificationChannel(CHANNEL, getString(R.string.notification_channel), NotificationManager.IMPORTANCE_LOW).apply {
          setShowBadge(false)
        },
      )
    }
    val open = PendingIntent.getActivity(
      this,
      0,
      Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP),
      PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )
    val stop = PendingIntent.getService(
      this,
      1,
      Intent(this, MiningService::class.java).setAction(ACTION_STOP),
      PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )
    return Notification.Builder(this, CHANNEL)
      .setSmallIcon(R.drawable.ic_stat_miner)
      .setContentTitle(getString(R.string.app_name))
      .setContentText(text)
      .setOngoing(ongoing)
      .setOnlyAlertOnce(true)
      .setShowWhen(false)
      .setCategory(Notification.CATEGORY_SERVICE)
      .setContentIntent(open)
      .addAction(Notification.Action.Builder(null as Icon?, getString(R.string.notification_stop), stop).build())
      .apply {
        if (Build.VERSION.SDK_INT >= 31) setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
      }
      .build()
  }

  /** The notification's Stop: the miner ends, mining stays off for the next start of the app, and the service goes. */
  private fun stopByPerson() {
    gone = true
    handler.post {
      NativeMiner.nativeStop(run, true)
      releaseWakeLock()
    }
    stopForeground(STOP_FOREGROUND_REMOVE)
    stopSelf()
  }

  override fun onDestroy() {
    gone = true
    handler.removeCallbacks(tick)
    // The miner ends and everything the service held is let go, on the service's thread, before it ends.
    handler.post {
      if (started) {
        runCatching { unregisterReceiver(changes) }
        if (Build.VERSION.SDK_INT >= 29) {
          (thermalListener as? PowerManager.OnThermalStatusChangedListener)?.let { power.removeThermalStatusListener(it) }
        }
      }
      if (!failed) NativeMiner.nativeStop(run, false)
      releaseWakeLock()
      // The ongoing notification goes with the service (the failure's stays: it is the person's to read and swipe away).
      if (!failed) getSystemService(NotificationManager::class.java).cancel(NOTIFICATION_ID)
      worker.quitSafely()
    }
    super.onDestroy()
  }
}
