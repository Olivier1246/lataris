package org.lataris.miner

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent

/**
 * The app's notification channel, and the plain notification that says mining could not come back by itself (Android
 * refused to let a restart from the background become a foreground service): it opens the app, which starts the miner
 * again since mining is still on. Not ongoing: the person can swipe it away.
 */
object Notices {
  const val CHANNEL = "mining"

  /** The miner's own notification (the service's, and a failure's). */
  const val MINING_ID = 1

  /** The "open the app to continue" notification: its own, so the service's end never takes it away. */
  const val RESUME_ID = 2

  fun channel(context: Context) {
    val manager = context.getSystemService(NotificationManager::class.java)
    if (manager.getNotificationChannel(CHANNEL) == null) {
      manager.createNotificationChannel(
        NotificationChannel(CHANNEL, context.getString(R.string.notification_channel), NotificationManager.IMPORTANCE_LOW).apply {
          setShowBadge(false)
        },
      )
    }
  }

  /** Whether the app's notifications can be seen: allowed (Android 13 and newer ask), and the channel not turned off. */
  fun visible(context: Context): Boolean {
    val manager = context.getSystemService(NotificationManager::class.java)
    if (!manager.areNotificationsEnabled()) return false
    return manager.getNotificationChannel(CHANNEL)?.importance != NotificationManager.IMPORTANCE_NONE
  }

  /** Opens the app's page. */
  fun openApp(context: Context): PendingIntent = PendingIntent.getActivity(
    context,
    0,
    Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP),
    PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
  )

  /** Mining is on but could not continue by itself: open the app to continue. Never throws. */
  fun resumeBlocked(context: Context) {
    runCatching {
      channel(context)
      val n = Notification.Builder(context, CHANNEL)
        .setSmallIcon(R.drawable.ic_stat_miner)
        .setContentTitle(context.getString(R.string.app_name))
        .setContentText(context.getString(R.string.notification_resume_blocked))
        .setStyle(Notification.BigTextStyle().bigText(context.getString(R.string.notification_resume_blocked)))
        .setContentIntent(openApp(context))
        .setAutoCancel(true)
        .setShowWhen(false)
        .build()
      context.getSystemService(NotificationManager::class.java).notify(RESUME_ID, n)
    }
  }

  /** The person or the app has the miner running again: the "open the app" notice is out of date. */
  fun clearResumeBlocked(context: Context) {
    runCatching { context.getSystemService(NotificationManager::class.java).cancel(RESUME_ID) }
  }
}
