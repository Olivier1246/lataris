package org.lataris.miner

import android.Manifest
import android.app.Activity
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.Message
import android.os.Messenger
import android.os.PowerManager
import android.os.RemoteException
import android.provider.Settings
import androidx.appcompat.app.AppCompatActivity
import app.tauri.PermissionState
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.Permission
import app.tauri.annotation.PermissionCallback
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin

// The window's side of the app: the private connection to the miner's process, the start and stop of the foreground
// service, Android's question about background use, and the browser. The native library calls these commands
// (src/device.rs); the page never does.

@InvokeArg
class UrlArgs {
  var url: String = ""
}

@InvokeArg
class CallArgs {
  var op: String = ""
  var body: String = ""
}

@InvokeArg
class StartArgs {
  var resume: Boolean = false
}

/** The only addresses the app opens in the browser: a block's page at the project's explorers. */
object ExplorerLinks {
  private val PREFIXES = listOf("https://explorer.lataris.com/block/", "https://testnet-explorer.lataris.com/block/")

  fun allowed(url: String): Boolean = PREFIXES.any { url.startsWith(it) && url.length == it.length + 64 && url.drop(it.length).all { c -> c in '0'..'9' || c in 'a'..'f' } }
}

@TauriPlugin(permissions = [Permission(strings = [Manifest.permission.POST_NOTIFICATIONS], alias = "notifications")])
class MinerPlugin(private val activity: Activity) : Plugin(activity) {
  private val prefs get() = activity.getSharedPreferences("miner", Context.MODE_PRIVATE)

  // ------------------------------------------------------------------------------- the connection to the miner

  /** Where the miner's answers arrive (the main thread: every field of the connection is touched there only). */
  private val main = Handler(Looper.getMainLooper()) { msg -> answered(msg); true }
  private val replyTo = Messenger(main)
  private var miner: Messenger? = null
  private var bound = false
  private var nextId = 1
  /** Requests waiting for the connection, then for their answer. */
  private val queued = ArrayDeque<Pair<Int, Bundle>>()
  private val pending = HashMap<Int, Invoke>()

  private val connection = object : ServiceConnection {
    override fun onServiceConnected(name: ComponentName?, binder: IBinder?) {
      miner = binder?.let { Messenger(it) }
      flush()
    }

    /** The miner's process ended: what waits is told; Android connects again once it is back. */
    override fun onServiceDisconnected(name: ComponentName?) {
      miner = null
      failAll("the miner's process ended")
    }

    override fun onBindingDied(name: ComponentName?) {
      miner = null
      runCatching { activity.unbindService(this) }
      bound = false
      failAll("the connection to the miner ended")
    }
  }

  private fun bind() {
    if (bound) return
    bound = try {
      activity.bindService(Intent(activity, MinerLink::class.java), this.connection, Context.BIND_AUTO_CREATE)
    } catch (e: Exception) {
      false
    }
    if (!bound) failAll("the miner's process could not be reached")
  }

  private fun flush() {
    val to = miner ?: return
    while (queued.isNotEmpty()) {
      val (id, data) = queued.removeFirst()
      try {
        to.send(Message.obtain(null, MinerLink.CALL, id, 0).also { it.data = data; it.replyTo = replyTo })
      } catch (e: RemoteException) {
        pending.remove(id)?.reject("the miner's process did not take the request: ${e.message}")
      }
    }
  }

  private fun answered(msg: Message) {
    if (msg.what != MinerLink.REPLY) return
    val invoke = pending.remove(msg.arg1) ?: return
    invoke.resolve(JSObject().put("body", msg.data.getString(MinerLink.BODY) ?: ""))
  }

  private fun failAll(why: String) {
    queued.clear()
    val waiting = pending.values.toList()
    pending.clear()
    waiting.forEach { it.reject(why) }
  }

  /** A request to the miner's process (src/link.rs): its JSON answer as `body`. */
  @Command
  fun call(invoke: Invoke) {
    val args = invoke.parseArgs(CallArgs::class.java)
    main.post {
      val id = nextId++
      pending[id] = invoke
      queued.addLast(id to Bundle().apply { putString(MinerLink.OP, args.op); putString(MinerLink.BODY, args.body) })
      bind()
      flush()
      // A change of the settings may start the miner again, which takes a while; nothing waits for ever.
      main.postDelayed({ pending.remove(id)?.reject("no answer from the miner") }, 120_000L)
    }
  }

  override fun onDestroy(activity: AppCompatActivity) {
    main.post {
      failAll("the window closed")
      if (bound) runCatching { this.activity.unbindService(connection) }
      bound = false
    }
    super.onDestroy(activity)
  }

  // ------------------------------------------------------------------------------- the service

  /**
   * Start the service: the person's Start, or with `resume` the app opened while mining was on. Android 13 and newer
   * ask the person once to allow the notification (the Stop control and the state live there); the answer does not stop
   * the miner, which runs either way.
   */
  @Command
  fun startService(invoke: Invoke) {
    val needsAsk = Build.VERSION.SDK_INT >= 33 &&
      getPermissionState("notifications") != PermissionState.GRANTED &&
      !prefs.getBoolean("asked_notifications", false)
    if (needsAsk) {
      prefs.edit().putBoolean("asked_notifications", true).apply()
      requestPermissionForAlias("notifications", invoke, "afterNotificationPermission")
    } else {
      begin(invoke)
    }
  }

  @PermissionCallback
  fun afterNotificationPermission(invoke: Invoke) {
    begin(invoke)
  }

  private fun begin(invoke: Invoke) {
    val resume = runCatching { invoke.parseArgs(StartArgs::class.java).resume }.getOrDefault(false)
    try {
      val action = if (resume) ResumeRules.ACTION_OPEN else ResumeRules.ACTION_START
      activity.startForegroundService(Intent(activity, MiningService::class.java).setAction(action))
      Notices.clearResumeBlocked(activity)
      invoke.resolve()
    } catch (e: Exception) {
      invoke.reject("the foreground service did not start: ${e.message}")
    }
  }

  /**
   * Android's own question whether the app may run without battery optimisation ("Allow background use" in Settings).
   * Offered, never required. Where a phone has no such question, its list of apps under battery optimisation opens.
   */
  @Command
  fun askBackgroundUse(invoke: Invoke) {
    val power = activity.getSystemService(Context.POWER_SERVICE) as PowerManager
    if (power.isIgnoringBatteryOptimizations(activity.packageName)) {
      invoke.resolve()
      return
    }
    val ask = Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:${activity.packageName}"))
    val list = Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS)
    for (intent in listOf(ask, list)) {
      try {
        activity.startActivity(intent)
        invoke.resolve()
        return
      } catch (e: Exception) {
        // The next one.
      }
    }
    invoke.reject("this phone has no setting for background use")
  }

  /** End the service, in the miner's process (its onDestroy ends the miner); the "open the app" notice goes too. */
  @Command
  fun stopService(invoke: Invoke) {
    activity.stopService(Intent(activity, MiningService::class.java))
    Notices.clearResumeBlocked(activity)
    invoke.resolve()
  }

  /**
   * The person's Stop, sent to the service itself when the private connection failed: the service turns mining off in
   * the miner's process and ends (started if it was not running: the app is in the foreground).
   */
  @Command
  fun sendStop(invoke: Invoke) {
    try {
      activity.startService(Intent(activity, MiningService::class.java).setAction(ResumeRules.ACTION_STOP))
      Notices.clearResumeBlocked(activity)
      invoke.resolve()
    } catch (e: Exception) {
      invoke.reject("the Stop could not be sent: ${e.message}")
    }
  }

  /** A block's page in the browser: nothing but the explorers' block addresses. */
  @Command
  fun openUrl(invoke: Invoke) {
    val url = invoke.parseArgs(UrlArgs::class.java).url
    if (!ExplorerLinks.allowed(url)) {
      invoke.reject("not an explorer block address")
      return
    }
    try {
      activity.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
      invoke.resolve()
    } catch (e: Exception) {
      invoke.reject("no browser: ${e.message}")
    }
  }
}
