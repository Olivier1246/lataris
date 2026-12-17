package org.lataris.miner

import android.app.ActivityManager
import android.app.NotificationManager
import android.content.Context
import android.os.PowerManager
import org.json.JSONObject
import java.io.File

/**
 * What the phone is (src/device.rs, `Facts`): its big cores, its memory, whether the app's notification may be shown,
 * and whether the app may run in the background without battery optimisation. Read in the miner's process, which owns
 * the miner, from any context: no activity is needed.
 */
object PhoneFacts {
  fun read(context: Context): JSONObject {
    val freqs = (File("/sys/devices/system/cpu").listFiles() ?: emptyArray())
      .filter { it.name.matches(Regex("cpu\\d+")) }
      .mapNotNull { runCatching { File(it, "cpufreq/cpuinfo_max_freq").readText().trim().toLong() }.getOrNull() }
    val cores = maxOf(Runtime.getRuntime().availableProcessors(), freqs.size)
    val memory = ActivityManager.MemoryInfo()
    (context.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager).getMemoryInfo(memory)
    val power = context.getSystemService(Context.POWER_SERVICE) as PowerManager
    return JSONObject()
      .put("bigCores", MiningRules.maxThreads(MiningRules.bigCores(freqs), cores))
      .put("ramMb", memory.totalMem / (1024 * 1024))
      .put("notifications", context.getSystemService(NotificationManager::class.java).areNotificationsEnabled())
      .put("backgroundAllowed", power.isIgnoringBatteryOptimizations(context.packageName))
  }
}
