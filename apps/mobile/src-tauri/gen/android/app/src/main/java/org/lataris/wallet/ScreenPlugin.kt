package org.lataris.wallet

import android.app.Activity
import android.view.Window
import android.view.WindowManager
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.Plugin

// FLAG_SECURE per screen (docs/ANDROID.md, "Security"): screenshots, screen recordings and the recent-apps picture are
// allowed on ordinary screens and blocked while a screen shows or takes secret material. The activity starts with
// the flag on (MainActivity); the native library calls `setSecure` when the page says whether a secret is on screen
// (its command `screen_secure`, which accepts a boolean only), and the page itself never calls this plugin.

/** Whether the window keeps FLAG_SECURE; a call whose argument cannot be read keeps it on. */
@InvokeArg
class SecureArgs {
  var secure: Boolean = true
}

object ScreenRules {
  /** Set or clear FLAG_SECURE on [window]; never in the emulator smoke build, which takes screenshots. On the UI thread. */
  fun apply(window: Window, secure: Boolean) {
    if (NativeBuild.allowsScreenshots()) return
    if (secure) {
      window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
    } else {
      window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
    }
  }
}

@TauriPlugin
class ScreenPlugin(private val activity: Activity) : Plugin(activity) {
  @Command
  fun setSecure(invoke: Invoke) {
    val secure = try {
      invoke.parseArgs(SecureArgs::class.java).secure
    } catch (e: Exception) {
      true
    }
    // A window's flags change on the UI thread only; the call answers once the flag is in force.
    activity.runOnUiThread {
      ScreenRules.apply(activity.window, secure)
      invoke.resolve()
    }
  }
}
