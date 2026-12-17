package org.lataris.miner

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.lataris.miner.ResumeRules.Unattended as U

class ResumeRulesTest {
  private val start = ResumeRules.Start.RUN
  private val end = ResumeRules.Start.END

  @Test
  fun aStickyRestartWithANullIntentMinesOnlyIfMiningIsOnAllowedAndVisible() {
    assertEquals(start, ResumeRules.onStart(null, wanted = true, allowed = true, notifications = true))
    assertEquals(end, ResumeRules.onStart(null, wanted = false, allowed = true, notifications = true))
    assertEquals(end, ResumeRules.onStart(null, wanted = true, allowed = false, notifications = true))
    assertEquals(end, ResumeRules.onStart(null, wanted = true, allowed = true, notifications = false))
  }

  @Test
  fun thePersonsStartsMineWheneverMiningIsOn_andAStrangeActionNever() {
    for (a in listOf(ResumeRules.ACTION_START, ResumeRules.ACTION_OPEN)) {
      // Not allowed unattended and notifications off: the person is there, it mines (and is visible in the app).
      assertEquals(a, start, ResumeRules.onStart(a, wanted = true, allowed = false, notifications = false))
      // A Stop that came first (the page's, or the notification's) is kept.
      assertEquals(a, end, ResumeRules.onStart(a, wanted = false, allowed = true, notifications = true))
      assertTrue(ResumeRules.attended(a))
    }
    assertEquals(end, ResumeRules.onStart(ResumeRules.ACTION_CONTINUE, wanted = true, allowed = false, notifications = true))
    assertEquals(start, ResumeRules.onStart(ResumeRules.ACTION_CONTINUE, wanted = true, allowed = true, notifications = true))
    assertFalse(ResumeRules.attended(ResumeRules.ACTION_CONTINUE))
    assertFalse(ResumeRules.attended(null))
    assertEquals(end, ResumeRules.onStart("android.intent.action.VIEW", wanted = true, allowed = true, notifications = true))
  }

  @Test
  fun aBootOrAnUpdateStartsTheMinerOnlyIfItWasOnAllowedAndVisible() {
    for (b in listOf(ResumeRules.BOOT_COMPLETED, ResumeRules.MY_PACKAGE_REPLACED)) {
      assertEquals(U.RESUME, ResumeRules.afterBroadcast(b, wanted = true, allowed = true, notifications = true))
      // Stop, then a reboot: it stays off.
      assertEquals(U.OFF, ResumeRules.afterBroadcast(b, wanted = false, allowed = false, notifications = true))
      // An update over 0.1.1's settings (mining_on left true by a swipe, never allowed): waits for the app.
      assertEquals(U.NOT_ALLOWED, ResumeRules.afterBroadcast(b, wanted = true, allowed = false, notifications = true))
      // Notifications off: nothing would be visible, it waits for the app.
      assertEquals(U.NO_NOTIFICATIONS, ResumeRules.afterBroadcast(b, wanted = true, allowed = true, notifications = false))
    }
    assertEquals(null, ResumeRules.afterBroadcast("android.intent.action.LOCKED_BOOT_COMPLETED", true, true, true))
    assertEquals(null, ResumeRules.afterBroadcast(null, true, true, true))
    // The constants are Android's own.
    assertEquals("android.intent.action.BOOT_COMPLETED", ResumeRules.BOOT_COMPLETED)
    assertEquals("android.intent.action.MY_PACKAGE_REPLACED", ResumeRules.MY_PACKAGE_REPLACED)
  }

  @Test
  fun onlyOurOwnCrashesCount_notEndsByTheSystemOrThePerson() {
    for (r in listOf(
      android.app.ApplicationExitInfo.REASON_CRASH, android.app.ApplicationExitInfo.REASON_CRASH_NATIVE,
      android.app.ApplicationExitInfo.REASON_ANR, android.app.ApplicationExitInfo.REASON_INITIALIZATION_FAILURE,
      android.app.ApplicationExitInfo.REASON_EXIT_SELF,
    )) assertTrue("$r", ResumeRules.isOurCrash(r))
    for (r in listOf(
      android.app.ApplicationExitInfo.REASON_LOW_MEMORY, android.app.ApplicationExitInfo.REASON_SIGNALED,
      android.app.ApplicationExitInfo.REASON_USER_REQUESTED, android.app.ApplicationExitInfo.REASON_USER_STOPPED,
      android.app.ApplicationExitInfo.REASON_OTHER, android.app.ApplicationExitInfo.REASON_PACKAGE_UPDATED,
      android.app.ApplicationExitInfo.REASON_PERMISSION_CHANGE, android.app.ApplicationExitInfo.REASON_EXCESSIVE_RESOURCE_USAGE,
      android.app.ApplicationExitInfo.REASON_FREEZER, android.app.ApplicationExitInfo.REASON_DEPENDENCY_DIED,
    )) assertFalse("$r", ResumeRules.isOurCrash(r))
    assertTrue("unknown: judged by timing", ResumeRules.isOurCrash(null))
  }

  @Test
  fun phonesThatKillAppsNeverMakeItGiveUp() {
    // Five quick ends in a row that Android attributes to itself (low memory, a maker's task killer): nothing counted.
    var rec = ResumeRules.Record(t0 - 10_000, 0)
    repeat(5) {
      val p = ResumeRules.plan(rec, t0, byPerson = false, ourCrash = false)
      assertFalse(p.giveUp)
      assertEquals(0L, p.delayMs)
      rec = ResumeRules.Record(t0 - 10_000, p.streak)
    }
    assertEquals(0, rec.streak)
    // Four real crashes, then the person opens the app (its own resume): the count starts again.
    assertEquals(ResumeRules.Plan(0, false, 0), ResumeRules.plan(ResumeRules.Record(t0 - 10_000, 4), t0, byPerson = true))
  }

  private val t0 = 1_800_000_000_000L
  private fun began(at: Long, streak: Int = 0) = ResumeRules.Record(at, streak)

  @Test
  fun afterACleanEndTheNextRunStartsAtOnce() {
    assertEquals(ResumeRules.Plan(0, false, 0), ResumeRules.plan(began(0), t0, byPerson = false))
  }

  @Test
  fun oneKillOrCrashComesBackAtOnce_andAfterALongRunTheStreakIsOver() {
    // Killed after a minute of mining: back at once (Android's own restart delay only).
    assertEquals(ResumeRules.Plan(0, false, 1), ResumeRules.plan(began(t0 - 60_000), t0, byPerson = false))
    // Ended after an hour (or a reboot after an hour): not a crash loop.
    assertEquals(ResumeRules.Plan(0, false, 0), ResumeRules.plan(began(t0 - 3_600_000, streak = 4), t0, byPerson = false))
    // A clock set back is no proof of a quick end.
    assertEquals(ResumeRules.Plan(0, false, 0), ResumeRules.plan(began(t0 + 50_000, streak = 3), t0, byPerson = false))
  }

  @Test
  fun quickEndsInARowWaitLongerEachTime_andTheFifthGivesUp() {
    val quick = t0 - 10_000
    val plans = (0..4).map { ResumeRules.plan(began(quick, streak = it), t0, byPerson = false) }
    assertEquals(listOf(0L, 15_000L, 60_000L, 300_000L), plans.take(4).map { it.delayMs })
    assertEquals(listOf(1, 2, 3, 4, 5), plans.map { it.streak })
    assertFalse(plans.take(4).any { it.giveUp })
    assertTrue("the fifth quick end in a row gives up", plans[4].giveUp)
    // The pauses grow and never shrink.
    assertTrue(plans.take(4).map { it.delayMs }.zipWithNext().all { (a, b) -> b >= a })
  }

  @Test
  fun aRunThatEndedWhileWaitingWaitsAgainAsLong_andThePersonsStartBeginsAfresh() {
    assertEquals(ResumeRules.Plan(60_000, false, 3), ResumeRules.plan(began(0, streak = 3), t0, byPerson = false))
    assertEquals(ResumeRules.Plan(0, false, 0), ResumeRules.plan(began(t0 - 1_000, streak = 4), t0, byPerson = true))
  }

  @Test
  fun aQuickEndIsOneWithinTwoMinutesOfTheMinersStart() {
    assertEquals(1, ResumeRules.plan(began(t0 - ResumeRules.QUICK_MS + 1), t0, false).streak)
    assertEquals(0, ResumeRules.plan(began(t0 - ResumeRules.QUICK_MS), t0, false).streak)
  }
}
