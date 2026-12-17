package org.lataris.miner

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log

/**
 * After a boot (once the phone has been unlocked: the app's files are in credential-encrypted storage) and after an
 * update of the app, starts the miner again, if and only if mining was on, the person started it or opened the app in
 * this version, and notifications are on ([ResumeRules.afterBroadcast]); otherwise it waits for the app to be opened. It runs in the
 * miner's process (`:miner`), so a boot never starts the window or its WebView.
 *
 * `android:exported="false"` is enough: both broadcasts are sent by the system itself (system_server, as SYSTEM_UID),
 * and the system may deliver to a component that is not exported (AOSP `ActivityManager.checkComponentPermission`:
 * "Root, system server get to do everything"; `BroadcastSkipPolicy` applies it to manifest receivers). The emulator
 * test proves the boot case on Android 17.
 *
 * Starting a foreground service from these two broadcasts is one of the exemptions from Android 12's rule against
 * starting one from the background ("Restrictions on starting a foreground service from the background",
 * developer.android.com/develop/background-work/services/fgs/restrictions-bg-start, the exemption "After the device
 * reboots and receives the ACTION_BOOT_COMPLETED, ACTION_LOCKED_BOOT_COMPLETED, or ACTION_MY_PACKAGE_REPLACED intent
 * action in a broadcast receiver"). Android 15 (apps targeting API 35 and newer) forbids BOOT_COMPLETED receivers to
 * start the types dataSync, camera, mediaPlayback, phoneCall, mediaProjection and microphone
 * (developer.android.com/about/versions/15/behavior-changes-15#fgs-boot-completed); specialUse, this service's type,
 * is not among them, and Android 16 and 17 add no type to that list (developer.android.com/develop/background-work/
 * services/fgs/changes, read 2026-12-17). Should a phone refuse all the same, nothing crashes: a plain notification
 * says so and opens the app, and mining stays on, so opening the app continues it.
 */
class BootReceiver : BroadcastReceiver() {
  override fun onReceive(context: Context, intent: Intent?) {
    val action = intent?.action
    if (action != ResumeRules.BOOT_COMPLETED && action != ResumeRules.MY_PACKAGE_REPLACED) return
    NativeMiner.ensure(context)
    val decision = ResumeRules.afterBroadcast(action, NativeMiner.nativeWanted(), NativeMiner.nativeResumable(), Notices.visible(context))
    val why = when (decision) {
      ResumeRules.Unattended.RESUME, null -> null
      ResumeRules.Unattended.OFF -> "mining is off, nothing starts"
      ResumeRules.Unattended.NOT_ALLOWED -> "mining was left on before this version's Start: it waits for the app to be opened"
      ResumeRules.Unattended.NO_NOTIFICATIONS -> "notifications are off, so mining would not be visible: it waits for the app to be opened"
    }
    if (decision != ResumeRules.Unattended.RESUME) {
      if (why != null) Log.i(TAG, "$action: $why")
      return
    }
    try {
      context.startForegroundService(Intent(context, MiningService::class.java).setAction(ResumeRules.ACTION_CONTINUE))
      Log.i(TAG, "$action: mining was on, the service is started again")
    } catch (e: Exception) {
      Log.w(TAG, "$action: mining was on, and Android refused to start the service: $e")
      Notices.resumeBlocked(context)
    }
  }

  private companion object {
    const val TAG = "lataris-miner"
  }
}
