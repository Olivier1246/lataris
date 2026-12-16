package org.lataris.miner

/**
 * When the phone holds the miner, and how many cores it may use. Plain functions of plain numbers, so a unit test
 * runs them (src/test/.../MiningRulesTest.kt); the service reads the phone and passes what it reads.
 *
 * The rules (docs/ANDROID.md, "Lataris Miner"): the miner waits while the phone is hot (the system's thermal status is
 * moderate or worse, or the battery is at 40.0 C or more), while battery saver is on, and, by default, while the phone
 * is not charging. It goes on again when none of them holds; after heat, only once the battery is under 38.0 C.
 */
object MiningRules {
  /** The reasons, as src/controller.rs reads them (0: none). */
  const val NONE = 0
  const val NOT_CHARGING = 1
  const val HOT = 2
  const val BATTERY_SAVER = 3

  /** What a run has told the library so far, before its first check: no reason, so that check always reports. */
  const val UNREPORTED = -1

  /** Whether the library is to be told [now], given what this run has [told] it: a run's first check always reports, so an earlier run's pause can never stay. */
  fun report(told: Int, now: Int): Boolean = told != now

  /** The library's states ([NativeMiner.nativeState]) in which the miner is at work: starting, reading headers, hashing. */
  private val WORKING_STATES = 1..3

  /**
   * Whether the service holds the wake lock: only while the phone lets the miner go ([reason] none) and the library
   * [state] is at work. Not while it is held by the phone, stopped, failed, or waiting on something else.
   */
  fun wantsWakeLock(reason: Int, state: Int): Boolean = reason == NONE && state in WORKING_STATES

  /** The library's state for a core that failed for good: the service ends. */
  const val STATE_FAILED = 5

  /** PowerManager.THERMAL_STATUS_MODERATE (API 29): the system says the phone is warm enough to limit apps. */
  const val THERMAL_MODERATE = 2

  /** The battery temperature, in degrees Celsius, from which the miner waits. */
  const val HOT_BATTERY_C = 40.0

  /** After heat the battery must be this much under [HOT_BATTERY_C] before the miner goes on again (no flicker at the line). */
  const val COOL_MARGIN_C = 2.0

  /** What the service read from the phone. */
  data class Inputs(
    /** The setting "only while charging". */
    val chargingOnly: Boolean,
    /** A charger is plugged in (AC, USB or wireless). */
    val charging: Boolean,
    /** PowerManager's thermal status, or -1 where the phone has none (before Android 10). */
    val thermalStatus: Int,
    /** The battery's temperature in degrees Celsius; null if the phone does not say. */
    val batteryC: Double?,
    /** Battery saver is on. */
    val batterySaver: Boolean,
    /** The miner is waiting for heat now (the last answer was [HOT]). */
    val heldForHeat: Boolean,
  )

  /** Whether the phone is hot: at the line, or still above the cool line after being hot. */
  fun hot(i: Inputs): Boolean {
    if (i.thermalStatus >= THERMAL_MODERATE) return true
    val c = i.batteryC ?: return false
    return if (i.heldForHeat) c >= HOT_BATTERY_C - COOL_MARGIN_C else c >= HOT_BATTERY_C
  }

  /** The reason the miner waits, or [NONE]. Heat first, then battery saver, then not charging. */
  fun pauseReason(i: Inputs): Int = when {
    hot(i) -> HOT
    i.batterySaver -> BATTERY_SAVER
    i.chargingOnly && !i.charging -> NOT_CHARGING
    else -> NONE
  }

  /** The cores that are big: those whose top frequency is within 65 % of the fastest core's. Empty or no readable frequency: 0. */
  fun bigCores(maxFreqsKhz: List<Long>): Int {
    val top = maxFreqsKhz.maxOrNull() ?: return 0
    if (top <= 0L) return 0
    return maxFreqsKhz.count { it * 100 >= top * 65 }
  }

  /** How many threads at most: the big cores, or half the cores where the phone does not say (never fewer than 1). */
  fun maxThreads(bigCores: Int, cores: Int): Int = if (bigCores > 0) bigCores else maxOf(1, cores / 2)

  /** "123 H/s", "1.23 kH/s", "1.23 MH/s": a hash rate for the notification. */
  fun rate(hashesPerSecond: Double, decimalPoint: Char = '.'): String {
    val (value, unit) = when {
      hashesPerSecond >= 1_000_000 -> hashesPerSecond / 1_000_000 to "MH/s"
      hashesPerSecond >= 1_000 -> hashesPerSecond / 1_000 to "kH/s"
      else -> hashesPerSecond to "H/s"
    }
    val digits = if (unit == "H/s") 0 else 2
    return String.format(java.util.Locale.ROOT, "%.${digits}f", value).replace('.', decimalPoint) + " " + unit
  }
}
