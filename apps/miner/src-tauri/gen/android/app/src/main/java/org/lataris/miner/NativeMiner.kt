package org.lataris.miner

import android.content.Context
import android.os.SystemClock

/**
 * The miner in the app's native library (src/native.rs), as the miner's process (`:miner`) calls it: the foreground
 * service, the private connection [MinerLink] and the [BootReceiver]. None of these calls may run on a thread that waits
 * for a start of the miner: the service runs them on its own thread.
 *
 * Loading the library starts nothing (no Tauri, no WebView: those start only when the window's activity calls them);
 * [ensure] creates the process's one controller over the app's data folder.
 */
object NativeMiner {
  init {
    System.loadLibrary("lataris_miner_lib")
  }

  /** How often at most the phone's facts are read again for the page's status requests. */
  private const val FACTS_EVERY_MS = 5_000L

  @Volatile private var ready = false
  @Volatile private var factsAt = 0L

  /**
   * Create the controller in this process, once, over the app's data folder: `Context.getDataDir()`, the folder Tauri's
   * `app_data_dir()` gives the window on Android, so the settings saved by any earlier version are the ones read. Then
   * tell it what the phone is.
   */
  @Synchronized
  fun ensure(context: Context) {
    if (ready) return
    nativeInit(context.applicationContext.dataDir.absolutePath)
    ready = true
    refreshFacts(context, force = true)
  }

  /** Tell the controller what the phone is now (at most every few seconds unless [force]). */
  fun refreshFacts(context: Context, force: Boolean = false) {
    val now = SystemClock.elapsedRealtime()
    if (!force && now - factsAt < FACTS_EVERY_MS) return
    factsAt = now
    nativeCall("facts", PhoneFacts.read(context.applicationContext).toString())
  }

  /** Create the controller over [dataDir] (a second call changes nothing). */
  @JvmStatic private external fun nativeInit(dataDir: String): Boolean

  /** A request of the window (src/link.rs): its operation and JSON body; the JSON answer. */
  @JvmStatic external fun nativeCall(op: String, body: String): String?

  /**
   * Every call that starts, stops or pauses the miner carries the number of the service run it comes from ([run],
   * counting up from 1 in this process): a late call of a run that a newer one has replaced (the old service ends
   * after a quick Stop and Start) changes nothing, so it can never stop the new run's miner.
   */

  /** Start the miner with the saved settings: 0 it runs, 1 no usable payout address, 2 the core refused, 3 the app is not ready. */
  @JvmStatic external fun nativeStart(run: Long): Int

  /** End the miner of [run]. [byUser]: the person's Stop, which also keeps mining off, after a reboot too. */
  @JvmStatic external fun nativeStop(run: Long, byUser: Boolean)

  /** The phone holds the miner ([MiningRules] reason, 0 none) or lets it go (0). */
  @JvmStatic external fun nativeSetPause(run: Long, reason: Int)

  /** 0 stopped, 1 starting, 2 reading headers, 3 mining, 4 held, 5 failed, 6 the phone's clock is wrong (nothing is hashed). */
  @JvmStatic external fun nativeState(): Int

  /** Hashes a second. */
  @JvmStatic external fun nativeHashrate(): Double

  /** The setting "only while charging". */
  @JvmStatic external fun nativeChargingOnly(): Boolean

  /** Whether the person has mining on (the saved settings). */
  @JvmStatic external fun nativeWanted(): Boolean
}
