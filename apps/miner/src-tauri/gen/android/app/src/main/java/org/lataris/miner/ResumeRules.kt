package org.lataris.miner

/**
 * When the miner comes back by itself, and how it avoids a loop of crashes. Plain functions of plain values, so a unit
 * test runs them (src/test/.../ResumeRulesTest.kt); [MiningService] and [BootReceiver] pass what they read.
 *
 * The rule (docs/ANDROID.md, "Lataris Miner"): once the person has pressed Start, mining goes on until they press Stop.
 * It comes back after the app is closed, after Android ends its process, after a reboot (once the phone has been
 * unlocked) and after an update, and only if the saved settings say mining is on: a Stop is kept, and nothing ever
 * starts that the person did not start. An unattended return also needs the person's Start or an opening of the app in
 * this version, and notifications on (so it is never hidden); otherwise it waits for the app to be opened.
 */
object ResumeRules {
  /** The person's Start (the page): a fresh start, whatever happened before. */
  const val ACTION_START = "org.lataris.miner.action.START"

  /** The app opened with mining on: the person's own too (they see it mine), so it also begins afresh. */
  const val ACTION_OPEN = "org.lataris.miner.action.OPEN"

  /** Unattended: the phone booted or the app was updated, and mining was on. */
  const val ACTION_CONTINUE = "org.lataris.miner.action.CONTINUE"

  /** The notification's Stop, and the page's when its connection to the miner failed. */
  const val ACTION_STOP = "org.lataris.miner.action.STOP"

  /** Intent.ACTION_BOOT_COMPLETED: sent once the phone has been unlocked after a boot (also after a restart of Android itself). */
  const val BOOT_COMPLETED = "android.intent.action.BOOT_COMPLETED"

  /** Intent.ACTION_MY_PACKAGE_REPLACED: sent to the app itself after it was updated. */
  const val MY_PACKAGE_REPLACED = "android.intent.action.MY_PACKAGE_REPLACED"

  /** What a start of the service does. */
  enum class Start {
    /** Mine: become a foreground service and start (or keep) the miner. */
    RUN,

    /** End at once: mining is off, it may not come back unattended, or the start is not one of ours. */
    END,
  }

  /** Whether the miner comes back unattended (a boot, an update, Android ending its process), and if not, why. */
  enum class Unattended {
    RESUME,

    /** Mining is off: the person pressed Stop (or never Start). */
    OFF,

    /**
     * Mining is on, but the person has neither pressed Start nor opened the app in this version (0.1.1 left mining on
     * when the app was swiped away, and promised that nothing starts by itself): it waits for the app to be opened.
     */
    NOT_ALLOWED,

    /** Notifications are off, so nothing of it would be visible: it waits for the app to be opened. */
    NO_NOTIFICATIONS,
  }

  /** The unattended rule: mining on, allowed by the person in this version, and notifications on. */
  fun unattended(wanted: Boolean, allowed: Boolean, notifications: Boolean): Unattended = when {
    !wanted -> Unattended.OFF
    !allowed -> Unattended.NOT_ALLOWED
    !notifications -> Unattended.NO_NOTIFICATIONS
    else -> Unattended.RESUME
  }

  /** Whether a start with [action] is the person's own (a fresh start: earlier quick ends are forgotten). */
  fun attended(action: String?): Boolean = action == ACTION_START || action == ACTION_OPEN

  /**
   * A start of the service with [action] (null: Android restarting a sticky service after its process ended). The
   * person's starts mine whenever mining is on; the unattended ones (null, [ACTION_CONTINUE]) follow [unattended].
   */
  fun onStart(action: String?, wanted: Boolean, allowed: Boolean, notifications: Boolean): Start = when (action) {
    ACTION_START, ACTION_OPEN -> if (wanted) Start.RUN else Start.END
    ACTION_CONTINUE, null -> if (unattended(wanted, allowed, notifications) == Unattended.RESUME) Start.RUN else Start.END
    else -> Start.END
  }

  /** What a broadcast with [action] does: null if it is not a boot or an update, else the unattended rule. */
  fun afterBroadcast(action: String?, wanted: Boolean, allowed: Boolean, notifications: Boolean): Unattended? =
    if (action == BOOT_COMPLETED || action == MY_PACKAGE_REPLACED) unattended(wanted, allowed, notifications) else null

  /** With notifications off, the app's window counts as gone this long after its last request (it asks every 2 s). */
  const val WINDOW_GONE_MS = 15_000L

  /**
   * Whether running mining is out of sight: its notification cannot be seen (notifications or the channel turned off)
   * and the app's window has not asked for [sinceWindowMs]. Then the service stops mining until the app is opened
   * (mining stays on), so mining is never out of sight.
   */
  fun outOfSight(notificationsVisible: Boolean, sinceWindowMs: Long): Boolean =
    !notificationsVisible && sinceWindowMs > WINDOW_GONE_MS

  // ------------------------------------------------------------------------------------------ crashes

  /**
   * Whether the end Android recorded for the miner's last process ([android.app.ApplicationExitInfo]'s reason, Android
   * 11 and newer; null where it said nothing) was a crash of ours: a Java or native crash, an ANR, a failure to start,
   * or the process ending itself. Ends by the system or the person (low memory, a kill, a Force stop, an update, a
   * changed permission, ...) are not. Unknown counts as ours, judged by its timing alone.
   */
  fun isOurCrash(reason: Int?): Boolean = when (reason) {
    null -> true
    android.app.ApplicationExitInfo.REASON_CRASH,
    android.app.ApplicationExitInfo.REASON_CRASH_NATIVE,
    android.app.ApplicationExitInfo.REASON_ANR,
    android.app.ApplicationExitInfo.REASON_INITIALIZATION_FAILURE,
    android.app.ApplicationExitInfo.REASON_EXIT_SELF,
    -> true
    else -> false
  }

  /** A run whose process ended within this long after its miner started ended "quickly": a crash, as far as can be told. */
  const val QUICK_MS = 120_000L

  /** After this many quick ends in a row the service gives up: mining is turned off and a notification says so. */
  const val GIVE_UP_AFTER = 5

  /** The pause before the miner starts again after the Nth quick end in a row (the first: none). */
  private val PAUSES_MS = longArrayOf(0L, 0L, 15_000L, 60_000L, 300_000L)

  /**
   * What the last run left in the run record. [beganAt]: when its miner started (wall clock, ms), 0 once it ended
   * cleanly or while it had not started its miner yet; [streak]: the quick ends in a row before it.
   */
  data class Record(val beganAt: Long, val streak: Int)

  /** What a new run does first: wait [delayMs], or [giveUp]; [streak] is what it records. */
  data class Plan(val delayMs: Long, val giveUp: Boolean, val streak: Int)

  /** The pause after [streak] quick ends in a row. */
  fun pauseFor(streak: Int): Long = PAUSES_MS[streak.coerceIn(0, PAUSES_MS.size - 1)]

  /**
   * The plan of a run that begins at [now] after [last]. A Start of the person begins afresh. A run whose predecessor
   * ended cleanly (Stop, a failure, the end of the service) or ended while still waiting starts after the pause its
   * streak says (none after a clean end). Otherwise the predecessor's process ended under it: quickly, it is one more in
   * the streak; after a long run (or a reboot after one), the streak is over. A clock that went back counts as long.
   * An end that Android attributes to the system or the person ([ourCrash] false, see [isOurCrash]) counts for nothing.
   */
  fun plan(last: Record, now: Long, byPerson: Boolean, ourCrash: Boolean = true): Plan {
    if (byPerson) return Plan(0L, false, 0)
    if (last.beganAt == 0L) return Plan(pauseFor(last.streak), false, last.streak)
    // Android says the system or the person ended it: not a crash, nothing counted, no pause.
    if (!ourCrash) return Plan(0L, false, last.streak)
    val ran = now - last.beganAt
    val streak = if (ran in 0 until QUICK_MS) last.streak + 1 else 0
    if (streak >= GIVE_UP_AFTER) return Plan(0L, true, streak)
    return Plan(pauseFor(streak), false, streak)
  }
}
