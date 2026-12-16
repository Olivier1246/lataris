package org.lataris.miner

/**
 * The miner in the app's native library (src/native.rs): what the foreground service calls. Every call is a plain
 * number, and none may run on the UI thread that waits for a start: the service runs them on its own thread.
 */
object NativeMiner {
  init {
    System.loadLibrary("lataris_miner_lib")
  }

  /**
   * Every call that starts, stops or pauses the miner carries the number of the service run it comes from ([run],
   * counting up from 1 in this process): a late call of a run that a newer one has replaced (the old service ends
   * after a quick Stop and Start) changes nothing, so it can never stop the new run's miner.
   */

  /** Start the miner with the saved settings: 0 it runs, 1 no usable payout address, 2 the core refused, 3 the app is not ready. */
  @JvmStatic external fun nativeStart(run: Long): Int

  /** End the miner of [run]. [byUser]: the person's Stop, which also keeps mining off for the next start of the app. */
  @JvmStatic external fun nativeStop(run: Long, byUser: Boolean)

  /** The phone holds the miner ([MiningRules] reason, 0 none) or lets it go (0). */
  @JvmStatic external fun nativeSetPause(run: Long, reason: Int)

  /** 0 stopped, 1 starting, 2 reading headers, 3 mining, 4 held, 5 failed, 6 the phone's clock is wrong (nothing is hashed). */
  @JvmStatic external fun nativeState(): Int

  /** Hashes a second. */
  @JvmStatic external fun nativeHashrate(): Double

  /** The setting "only while charging". */
  @JvmStatic external fun nativeChargingOnly(): Boolean

  /** Whether the person has mining on. */
  @JvmStatic external fun nativeWanted(): Boolean
}
