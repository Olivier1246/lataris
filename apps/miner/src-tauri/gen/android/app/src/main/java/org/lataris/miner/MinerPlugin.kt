package org.lataris.miner

import android.Manifest
import android.app.Activity
import android.app.ActivityManager
import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import app.tauri.PermissionState
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.Permission
import app.tauri.annotation.PermissionCallback
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File

// The phone's side of the app: the foreground service, what the phone is, and the browser. The native library calls
// these commands (src/device.rs); the page never does.

@InvokeArg
class UrlArgs {
  var url: String = ""
}

/** The only addresses the app opens in the browser: a block's page at the project's explorers. */
object ExplorerLinks {
  private val PREFIXES = listOf("https://explorer.lataris.com/block/", "https://testnet-explorer.lataris.com/block/")

  fun allowed(url: String): Boolean = PREFIXES.any { url.startsWith(it) && url.length == it.length + 64 && url.drop(it.length).all { c -> c in '0'..'9' || c in 'a'..'f' } }
}

@TauriPlugin(permissions = [Permission(strings = [Manifest.permission.POST_NOTIFICATIONS], alias = "notifications")])
class MinerPlugin(private val activity: Activity) : Plugin(activity) {
  private val prefs get() = activity.getSharedPreferences("miner", Context.MODE_PRIVATE)

  /** What the phone is: its big cores, its memory, and whether its notification may be shown. */
  @Command
  fun facts(invoke: Invoke) {
    val freqs = (File("/sys/devices/system/cpu").listFiles() ?: emptyArray())
      .filter { it.name.matches(Regex("cpu\\d+")) }
      .mapNotNull { runCatching { File(it, "cpufreq/cpuinfo_max_freq").readText().trim().toLong() }.getOrNull() }
    val cores = maxOf(Runtime.getRuntime().availableProcessors(), freqs.size)
    val memory = ActivityManager.MemoryInfo()
    (activity.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager).getMemoryInfo(memory)
    val reply = JSObject()
    reply.put("bigCores", MiningRules.maxThreads(MiningRules.bigCores(freqs), cores))
    reply.put("ramMb", memory.totalMem / (1024 * 1024))
    reply.put("notifications", activity.getSystemService(NotificationManager::class.java).areNotificationsEnabled())
    invoke.resolve(reply)
  }

  /**
   * Start the service. Android 13 and newer ask the person once to allow the notification (the Stop control and
   * the state live there); the answer does not stop the miner, which runs either way.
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
    try {
      activity.startForegroundService(Intent(activity, MiningService::class.java).setAction(MiningService.ACTION_START))
      invoke.resolve()
    } catch (e: Exception) {
      invoke.reject("the foreground service did not start: ${e.message}")
    }
  }

  /** End the service (its onDestroy ends the miner). */
  @Command
  fun stopService(invoke: Invoke) {
    activity.stopService(Intent(activity, MiningService::class.java))
    invoke.resolve()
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
