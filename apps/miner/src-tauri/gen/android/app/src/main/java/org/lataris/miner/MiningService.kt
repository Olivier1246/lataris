package org.lataris.miner

import android.app.ActivityManager
import android.app.Notification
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
import android.os.SystemClock
import android.util.Log

/**
 * The foreground service that mines (docs/ANDROID.md, "Lataris Miner"), in a process of its own (`:miner`): closing
 * the app's window, or Android ending the window's process, never touches it. Its ongoing notification shows the state
 * and the hash rate with a Stop action whenever it runs, so mining goes on with the screen off and is never hidden.
 *
 * Once the person has pressed Start, mining goes on until they press Stop ([ResumeRules]): the service is sticky (when
 * Android ends its process, Android starts it again with a null intent), [BootReceiver] starts it after a reboot or an
 * update, and the app starts it when opened with mining on. The unattended returns need mining on, the person's Start
 * or an opening of the app in this version, and notifications on; otherwise the miner waits for the app to be opened.
 * A Stop (the page's or the notification's) is saved at once, so nothing brings it back. If Android refuses a restart
 * from the background the foreground state (Android 12 and newer can), nothing crashes: a plain notification opens the
 * app. A process that keeps ending quickly by a crash of ours (Android's record of why it ended, from Android 11) is
 * started again after growing pauses, and given up after [ResumeRules.GIVE_UP_AFTER] quick ends in a row (mining off,
 * the page and a notification say so).
 *
 * The core runs only while nothing holds the phone ([MiningRules.CoreGate]): a reason to wait pauses it at once and
 * ends it after a while, so a waiting miner neither follows the network nor checks headers with RandomX; it starts
 * again when the wait is over.
 *
 * Everything that touches the native library runs on this service's own thread: starting the miner takes a while.
 * [MiningRules] says when the phone holds the miner; this class reads the phone (charger, battery temperature, the
 * system's thermal status, battery saver), tells the library, and holds a partial wake lock only while the miner works
 * ([MiningRules.wantsWakeLock]: starting, reading headers or mining, and not held by the phone). A core that fails for
 * good ends the service too, turns mining off, and leaves a notification that says so.
 */
class MiningService : Service() {
  companion object {
    private const val TICK_MS = 5_000L
    private const val TAG = "lataris-miner"

    /** Counts this process's service runs from 1; each run's number goes with its calls to the library ([NativeMiner]). */
    private val runs = java.util.concurrent.atomic.AtomicLong(0)

    /** The wake lock times out by itself if the service is ever killed; each tick that finds mining on takes it again. */
    private const val WAKE_LOCK_MS = 10L * 60 * 1000

    /** The wake lock held until a core's end outlasts that moment by this much. */
    private const val IDLE_GRACE_MS = 5_000L
  }

  /** This run's number: its calls to the library carry it, so a late call of an older service changes nothing. */
  private val run = runs.incrementAndGet()

  /** This run's name in the run record (a run of an earlier process has another). */
  private val owner = "${android.os.Process.myPid()}-$run"
  private lateinit var worker: HandlerThread
  private lateinit var handler: Handler
  private lateinit var record: RunRecord
  private var wakeLock: PowerManager.WakeLock? = null
  private var started = false

  /** The person pressed Start for this run (a fresh start: no pause for earlier crashes). */
  private var byPerson = false

  /** Waiting before the miner starts again after quick ends of earlier runs. */
  @Volatile private var waiting = false

  /** A core of this run is up (started, and not ended while the phone holds the miner). */
  private var coreUp = false
  private var gate = MiningRules.CoreGate()

  /** Since when the library says "starting" (elapsedRealtime), 0 while it does not. */
  private var startingSince = 0L

  /** The newest start of this service: a stop names it, so a start that arrived meanwhile is never cut off. */
  @Volatile private var lastStartId = 0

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
      if (!NativeMiner.nativeWanted()) {
        endQuietly()
        return
      }
      val sinceWindow = SystemClock.elapsedRealtime() - MinerLink.lastRequestAt
      if (ResumeRules.outOfSight(Notices.visible(this@MiningService), sinceWindow)) {
        // Notifications (or the channel) were turned off and the app is closed: nothing of the mining can be seen.
        // It stops until the app is opened; mining stays on.
        Log.i(TAG, "notifications are off and the app is closed: mining stops until the app is opened")
        endQuietly(keepOn = true)
        return
      }
      evaluate()
      if (NativeMiner.nativeState() == MiningRules.STATE_FAILED) {
        endWithFailure(getString(R.string.notification_error))
        return
      }
      show()
      handler.postDelayed(this, TICK_MS)
    }
  }

  /** The receivers and the thermal listener are registered (once per instance, whatever revives it). */
  private var watching = false

  /** A look at the phone when a held core is due to end (posted for that moment, under a wake lock until then). */
  private val idleCheck = Runnable { evaluate() }

  /** The end of a pause after quick ends. */
  private val delayedStart = Runnable {
    waiting = false
    evaluate()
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
    record = RunRecord(this)
  }

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    lastStartId = startId
    val action = intent?.action
    if (action == ResumeRules.ACTION_STOP) {
      stopByPerson(startId)
      return START_NOT_STICKY
    }
    NativeMiner.ensure(this)
    val wanted = NativeMiner.nativeWanted()
    val allowed = NativeMiner.nativeResumable()
    val visible = Notices.visible(this)
    val how = action ?: "restart by Android"
    if (ResumeRules.onStart(action, wanted, allowed, visible) == ResumeRules.Start.END) {
      Log.i(TAG, "service start ($how): ${ResumeRules.unattended(wanted, allowed, visible)}, the service ends")
      // A start through startForegroundService must be answered with startForeground, even one that ends at once.
      if (intent != null) enterForeground(getString(R.string.notification_starting))
      if (!started || gone || failed) {
        gone = true
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf(startId)
      }
      return START_NOT_STICKY
    }
    // Within seconds of startForegroundService: the notification first, the miner after.
    if (!enterForeground(if (started && !gone && !failed) statusText() else getString(R.string.notification_starting))) {
      // Android 12 and newer may refuse a start from the background (a restart after the process ended, without an
      // exemption): no crash; mining stays on, and the notification opens the app, which starts it again.
      Log.w(TAG, "service start ($how): Android refused the foreground service")
      Notices.resumeBlocked(this)
      if (!started || gone || failed) {
        gone = true
        stopSelf(startId)
      }
      return START_NOT_STICKY
    }
    Log.i(TAG, "service start ($how): mining is on, run $run")
    Notices.clearResumeBlocked(this)
    if (ResumeRules.attended(action)) byPerson = true
    if (gone || failed) {
      // A Stop, a failure or the give-up came first, and this newer start kept the service (stopSelf(startId) leaves
      // it for the newer start): mining was turned on again, so this instance begins again from the start.
      handler.post {
        handler.removeCallbacks(tick)
        handler.removeCallbacks(idleCheck)
        handler.removeCallbacks(delayedStart)
        gone = false
        failed = false
        waiting = false
        started = false
        coreUp = false
        reason = MiningRules.UNREPORTED
        gate = MiningRules.CoreGate()
        begin()
      }
    } else {
      handler.post { begin() }
    }
    // Sticky: if Android ends this process, it starts the service again (a null intent), which mines again only if
    // the unattended rule allows it.
    return START_STICKY
  }

  /** Become (or stay) the foreground service with [text]; false if Android refuses. */
  private fun enterForeground(text: String): Boolean = try {
    val n = notification(text)
    when {
      Build.VERSION.SDK_INT >= 34 -> startForeground(Notices.MINING_ID, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
      Build.VERSION.SDK_INT >= 29 -> startForeground(Notices.MINING_ID, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_MANIFEST)
      else -> startForeground(Notices.MINING_ID, n)
    }
    true
  } catch (e: Exception) {
    // ForegroundServiceStartNotAllowedException (Android 12 and newer), or a SecurityException.
    Log.w(TAG, "startForeground: $e")
    false
  }

  /** On the service's thread: watch the phone, then start the miner (after a pause if earlier runs ended quickly). */
  private fun begin() {
    if (started || gone || failed) return
    started = true
    if (!watching) {
      watching = true
      val filter = IntentFilter().apply {
        addAction(Intent.ACTION_BATTERY_CHANGED)
        addAction(PowerManager.ACTION_POWER_SAVE_MODE_CHANGED)
        addAction(Intent.ACTION_SCREEN_OFF)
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
    }
    val plan = ResumeRules.plan(record.read(), System.currentTimeMillis(), byPerson, lastEndWasOurCrash())
    record.waiting(owner, plan.streak)
    if (plan.giveUp) {
      Log.w(TAG, "the miner ended quickly ${plan.streak} times in a row: mining is turned off")
      failed = true
      NativeMiner.nativeGiveUp()
      record.ended(owner)
      releaseWakeLock()
      if (!gone) showFailure(getString(R.string.notification_crashed))
      stopForeground(STOP_FOREGROUND_DETACH)
      stopSelf(lastStartId)
      return
    }
    if (plan.delayMs > 0) {
      Log.w(TAG, "the miner ended quickly ${plan.streak} times in a row: starting again in ${plan.delayMs / 1000} s")
      waiting = true
      handler.postDelayed(delayedStart, plan.delayMs)
    }
    tick.run()
  }

  /**
   * Whether the miner's last process ended by a crash of ours, as Android recorded it (Android 11 and newer). Where it
   * cannot tell (an older Android, no record, no process noted) the timing alone decides.
   */
  private fun lastEndWasOurCrash(): Boolean {
    if (Build.VERSION.SDK_INT < 30) return true
    val pid = record.pid()
    if (pid == 0) return true
    val info = runCatching {
      getSystemService(ActivityManager::class.java).getHistoricalProcessExitReasons(packageName, pid, 1).firstOrNull()
    }.getOrNull()
    if (info != null) Log.i(TAG, "the miner's last process ($pid) ended: reason ${info.reason}, ${info.description ?: ""}")
    return ResumeRules.isOurCrash(info?.reason)
  }

  /** On the service's thread: start the core (the phone lets it go). */
  private fun startCore() {
    if (gone || failed) return
    record.began(owner, System.currentTimeMillis(), android.os.Process.myPid())
    val code = NativeMiner.nativeStart(run)
    if (code != 0) {
      endWithFailure(getString(R.string.notification_error))
      return
    }
    coreUp = true
  }

  /**
   * The core failed for good or would not start: the library keeps why for the page, the person's choice is turned off
   * so nothing retries by itself (after a reboot neither), one notification (not ongoing) says [why], and the service
   * ends and lets everything go.
   */
  private fun endWithFailure(why: String) {
    failed = true
    NativeMiner.nativeStop(run, true)
    coreUp = false
    record.ended(owner)
    releaseWakeLock()
    if (!gone) showFailure(why)
    stopForeground(STOP_FOREGROUND_DETACH)
    stopSelf(lastStartId)
  }

  /**
   * Mining was turned off elsewhere (the page's Stop reached the miner first), or with [keepOn] it is out of sight
   * (notifications off, the app closed) and stops until the app is opened: the service ends quietly.
   */
  private fun endQuietly(keepOn: Boolean = false) {
    if (keepOn) Log.i(TAG, "mining stays on and goes on when the app is opened")
    gone = true
    NativeMiner.nativeStop(run, false)
    coreUp = false
    record.ended(owner)
    releaseWakeLock()
    getSystemService(NotificationManager::class.java).cancel(Notices.MINING_ID)
    stopForeground(STOP_FOREGROUND_REMOVE)
    stopSelf(lastStartId)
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
    val held = MiningRules.pauseReason(inputs)
    if (MiningRules.report(reason, held)) {
      reason = held
      NativeMiner.nativeSetPause(run, held)
    }
    // The core runs only while nothing holds the phone (not during a pause after quick ends either).
    val now = SystemClock.elapsedRealtime()
    if (!waiting) {
      when (gate.step(now, reason, coreUp, power.isInteractive)) {
        MiningRules.CoreAction.START -> startCore()
        MiningRules.CoreAction.IDLE -> {
          Log.i(TAG, "the phone holds the miner (reason $reason): its core ends until the wait is over")
          NativeMiner.nativeIdle(run)
          coreUp = false
        }
        MiningRules.CoreAction.NOTHING -> Unit
      }
    }
    if (gone || failed) return
    val state = NativeMiner.nativeState()
    startingSince = if (state == MiningRules.STATE_STARTING) (if (startingSince == 0L) now else startingSince) else 0L
    val startingFor = if (startingSince == 0L) 0L else now - startingSince
    val dueIn = if (waiting) null else gate.idleDueIn(now, reason, coreUp)
    handler.removeCallbacks(idleCheck)
    when {
      // A held core is due to end: stay awake until then and look again exactly then, so a paused light client does
      // not run on for long in deep sleep.
      dueIn != null -> {
        holdWakeLock(dueIn + IDLE_GRACE_MS)
        handler.postDelayed(idleCheck, dueIn)
      }
      MiningRules.wakeLock(reason, state, startingFor, waiting) -> holdWakeLock()
      else -> releaseWakeLock()
    }
  }

  private fun holdWakeLock(timeoutMs: Long = WAKE_LOCK_MS) {
    val lock = wakeLock ?: power.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "LatarisMiner:mining").also {
      it.setReferenceCounted(false)
      wakeLock = it
    }
    lock.acquire(timeoutMs)
  }

  private fun releaseWakeLock() {
    wakeLock?.let { if (it.isHeld) it.release() }
  }

  /** The notification's text for the state the library is in. */
  private fun statusText(): String {
    if (waiting) return getString(R.string.notification_restarting)
    return when (NativeMiner.nativeState()) {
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
  }

  private fun decimalPoint(): Char = java.text.DecimalFormatSymbols.getInstance(resources.configuration.locales[0]).decimalSeparator

  private fun show() {
    if (gone) return
    getSystemService(NotificationManager::class.java).notify(Notices.MINING_ID, notification(statusText()))
  }

  /** The failure stays after the service is gone, so it is a plain notification the person can swipe away. */
  private fun showFailure(why: String) {
    getSystemService(NotificationManager::class.java).notify(Notices.MINING_ID, notification(why, ongoing = false))
  }

  private fun notification(text: String, ongoing: Boolean = true): Notification {
    Notices.channel(this)
    val stop = PendingIntent.getService(
      this,
      1,
      Intent(this, MiningService::class.java).setAction(ResumeRules.ACTION_STOP),
      PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )
    return Notification.Builder(this, Notices.CHANNEL)
      .setSmallIcon(R.drawable.ic_stat_miner)
      .setContentTitle(getString(R.string.app_name))
      .setContentText(text)
      .setStyle(Notification.BigTextStyle().bigText(text))
      .setOngoing(ongoing)
      .setOnlyAlertOnce(true)
      .setShowWhen(false)
      .setCategory(Notification.CATEGORY_SERVICE)
      .setContentIntent(Notices.openApp(this))
      .apply {
        // A failure's notification has nothing left to stop.
        if (ongoing) addAction(Notification.Action.Builder(null as Icon?, getString(R.string.notification_stop), stop).build())
        if (Build.VERSION.SDK_INT >= 31) setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
      }
      .build()
  }

  /**
   * The notification's Stop (or the page's, when its connection to the miner failed): mining is turned off at once,
   * whatever run is mining (the library's Stop wins over the run check), it stays off after a reboot too, the "open the
   * app" notice goes, and the service ends. [startId]: a start that arrived after this Stop keeps the service.
   */
  private fun stopByPerson(startId: Int) {
    gone = true
    NativeMiner.ensure(this)
    NativeMiner.nativeCall("unwant", "")
    Notices.clearResumeBlocked(this)
    // Mining is already off (above). The posted call only ends the core: a person's Start pressed right after this
    // Stop must not be undone by it.
    handler.post {
      NativeMiner.nativeStop(run, false)
      coreUp = false
      record.ended(owner)
      releaseWakeLock()
    }
    stopForeground(STOP_FOREGROUND_REMOVE)
    stopSelf(startId)
  }

  override fun onDestroy() {
    gone = true
    handler.removeCallbacks(tick)
    handler.removeCallbacks(delayedStart)
    handler.removeCallbacks(idleCheck)
    // The miner ends and everything the service held is let go, on the service's thread, before it ends.
    handler.post {
      if (watching) {
        runCatching { unregisterReceiver(changes) }
        if (Build.VERSION.SDK_INT >= 29) {
          (thermalListener as? PowerManager.OnThermalStatusChangedListener)?.let { power.removeThermalStatusListener(it) }
        }
      }
      if (!failed) NativeMiner.nativeStop(run, false)
      // A clean end: the next run starts without a pause (a run of a newer service keeps its own record).
      record.ended(owner)
      releaseWakeLock()
      // The ongoing notification goes with the service (the failure's stays: it is the person's to read and swipe away).
      if (!failed) getSystemService(NotificationManager::class.java).cancel(Notices.MINING_ID)
      worker.quitSafely()
    }
    super.onDestroy()
  }
}

/**
 * What the last run of the service left, in the miner's process's own preferences (that process alone reads and
 * writes them): when its miner started, and the quick ends in a row before it ([ResumeRules.plan]). A run marks
 * itself when it begins and when its miner starts, and clears the mark when it ends cleanly; a mark left behind means
 * the process ended under it. Written with commit(), so a crash right after still finds it.
 */
class RunRecord(context: Context) {
  private val prefs = context.getSharedPreferences("miner_runs", Context.MODE_PRIVATE)

  fun read(): ResumeRules.Record = ResumeRules.Record(prefs.getLong("began_at", 0L), prefs.getInt("streak", 0))

  /** A run begins (its miner not started yet), after [streak] quick ends in a row. */
  fun waiting(owner: String, streak: Int) {
    prefs.edit().putString("owner", owner).putLong("began_at", 0L).putInt("streak", streak).commit()
  }

  /** The run's miner starts at [at], in the process [pid] (whose end Android records). */
  fun began(owner: String, at: Long, pid: Int) {
    if (prefs.getString("owner", "") == owner) prefs.edit().putLong("began_at", at).putInt("pid", pid).commit()
  }

  /** The process of the last run whose miner started, 0 if none. */
  fun pid(): Int = prefs.getInt("pid", 0)

  /** The run ended cleanly: nothing is left to count. A run that is no longer the newest changes nothing. */
  fun ended(owner: String) {
    if (prefs.getString("owner", "") == owner) prefs.edit().putString("owner", "").putLong("began_at", 0L).putInt("streak", 0).commit()
  }
}
