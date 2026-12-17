package org.lataris.miner

/**
 * When the miner comes back by itself, and how it avoids a loop of crashes. Plain functions of plain values, so a unit
 * test runs them (src/test/.../ResumeRulesTest.kt); [MiningService] and [BootReceiver] pass what they read.
 *
 * The rule (docs/ANDROID.md, "Lataris Miner"): once the person has pressed Start, mining goes on until they press Stop.
 * It comes back after the app is closed, after Android ends its process, after a reboot (once the phone has been
 * unlocked) and after an update, and only if the saved settings say mining is on: a Stop is kept, and nothing ever
 * starts that the person did not start.
 */
object ResumeRules {
  /** The person's Start (the page): a fresh start, whatever happened before. */
  const val ACTION_START = "org.lataris.miner.action.START"

  /** Mining was left on: the app opened, the phone booted, the app updated. */
  const val ACTION_RESUME = "org.lataris.miner.action.RESUME"

  /** The notification's Stop. */
  const val ACTION_STOP = "org.lataris.miner.action.STOP"

  /** Intent.ACTION_BOOT_COMPLETED: sent once the phone has been unlocked after a boot (also after a restart of Android itself). */
  const val BOOT_COMPLETED = "android.intent.action.BOOT_COMPLETED"

  /** Intent.ACTION_MY_PACKAGE_REPLACED: sent to the app itself after it was updated. */
  const val MY_PACKAGE_REPLACED = "android.intent.action.MY_PACKAGE_REPLACED"

  /** What a start of the service does. */
  enum class Start {
    /** Mine: become a foreground service and start (or keep) the miner. */
    RUN,

    /** End at once: mining is off (or the start is not one of ours). */
    END,
  }

  /**
   * A start of the service with [action] (null: Android restarting a sticky service after its process ended), while the
   * saved settings say mining is [wanted] or not.
   */
  fun onStart(action: String?, wanted: Boolean): Start = when (action) {
    ACTION_START, ACTION_RESUME, null -> if (wanted) Start.RUN else Start.END
    else -> Start.END
  }

  /** Whether a broadcast with [action] starts the service: a boot or an update, and only with mining on. */
  fun resumeAfter(action: String?, wanted: Boolean): Boolean =
    wanted && (action == BOOT_COMPLETED || action == MY_PACKAGE_REPLACED)

  // ------------------------------------------------------------------------------------------ crashes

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
   */
  fun plan(last: Record, now: Long, byPerson: Boolean): Plan {
    if (byPerson) return Plan(0L, false, 0)
    if (last.beganAt == 0L) return Plan(pauseFor(last.streak), false, last.streak)
    val ran = now - last.beganAt
    val streak = if (ran in 0 until QUICK_MS) last.streak + 1 else 0
    if (streak >= GIVE_UP_AFTER) return Plan(0L, true, streak)
    return Plan(pauseFor(streak), false, streak)
  }
}
