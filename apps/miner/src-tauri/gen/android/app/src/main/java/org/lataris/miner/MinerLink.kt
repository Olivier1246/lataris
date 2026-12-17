package org.lataris.miner

import android.app.Service
import android.content.Intent
import android.os.Bundle
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.Message
import android.os.Messenger
import android.os.Process
import android.os.RemoteException
import android.util.Log
import java.util.concurrent.Executors
import java.util.concurrent.RejectedExecutionException

/**
 * The private connection to the miner (src/link.rs): a bound service in the miner's process (`:miner`,
 * `exported="false"`, so only this app can bind it), through which the window's process asks for the state and sends
 * start, stop and the settings. The miner's process owns the controller; the window owns nothing but the page.
 *
 * A request is a [Message] of [CALL] with the operation and the JSON body; the answer goes back to its `replyTo` as a
 * [REPLY] with the same `arg1` and the JSON answer. Requests run on a small pool, so the page's status requests are
 * answered while a change of the settings starts the miner again.
 */
class MinerLink : Service() {
  companion object {
    const val CALL = 1
    const val REPLY = 2
    const val OP = "op"
    const val BODY = "body"
    private const val TAG = "lataris-miner"

    /** When the app's window last asked (elapsedRealtime): it asks every 2 s while its page is shown. */
    @Volatile var lastRequestAt = 0L
      private set
  }

  private val pool = Executors.newCachedThreadPool()
  private lateinit var messenger: Messenger

  /** Set in onDestroy: a request that arrives after it (a message already queued) is dropped, never a crash. */
  @Volatile private var destroyed = false

  override fun onCreate() {
    super.onCreate()
    NativeMiner.ensure(this)
    messenger = Messenger(Handler(Looper.getMainLooper()) { msg -> handle(msg); true })
  }

  private fun handle(msg: Message) {
    // Only this app's own processes (the service is not exported; this says so again).
    if (destroyed || msg.what != CALL || msg.sendingUid != Process.myUid()) return
    val op = msg.data.getString(OP) ?: ""
    val body = msg.data.getString(BODY) ?: ""
    val replyTo = msg.replyTo ?: return
    val id = msg.arg1
    lastRequestAt = android.os.SystemClock.elapsedRealtime()
    try {
      pool.execute {
        // The phone's facts can change while the app is open (notifications allowed, background use allowed).
        NativeMiner.refreshFacts(this)
        val answer = NativeMiner.nativeCall(op, body) ?: """{"error":"no answer"}"""
        try {
          replyTo.send(Message.obtain(null, REPLY, id, 0).apply { data = Bundle().apply { putString(BODY, answer) } })
        } catch (e: RemoteException) {
          Log.i(TAG, "the window went away before its answer: $e")
        }
      }
    } catch (e: RejectedExecutionException) {
      // The link is ending: the window's request is left unanswered (it times out there, and the page reads the file).
      Log.i(TAG, "a request after the link ended: $e")
    }
  }

  override fun onBind(intent: Intent?): IBinder = messenger.binder

  override fun onDestroy() {
    destroyed = true
    pool.shutdown()
    super.onDestroy()
  }
}
