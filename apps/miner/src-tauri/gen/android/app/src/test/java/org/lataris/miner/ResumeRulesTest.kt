package org.lataris.miner

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ResumeRulesTest {
  private val start = ResumeRules.Start.RUN
  private val end = ResumeRules.Start.END

  @Test
  fun aStickyRestartWithANullIntentMinesOnlyIfMiningIsOn() {
    assertEquals(start, ResumeRules.onStart(null, wanted = true))
    assertEquals(end, ResumeRules.onStart(null, wanted = false))
  }

  @Test
  fun aStartOrAResumeMinesOnlyIfMiningIsOn_andAStrangeActionNever() {
    assertEquals(start, ResumeRules.onStart(ResumeRules.ACTION_START, wanted = true))
    assertEquals(start, ResumeRules.onStart(ResumeRules.ACTION_RESUME, wanted = true))
    // A Stop that came first (the page's, or the notification's) is kept.
    assertEquals(end, ResumeRules.onStart(ResumeRules.ACTION_RESUME, wanted = false))
    assertEquals(end, ResumeRules.onStart(ResumeRules.ACTION_START, wanted = false))
    assertEquals(end, ResumeRules.onStart("android.intent.action.VIEW", wanted = true))
  }

  @Test
  fun aBootOrAnUpdateStartsTheMinerOnlyIfItWasOn() {
    assertTrue(ResumeRules.resumeAfter(ResumeRules.BOOT_COMPLETED, wanted = true))
    assertTrue(ResumeRules.resumeAfter(ResumeRules.MY_PACKAGE_REPLACED, wanted = true))
    // Stop, then a reboot: it stays off.
    assertFalse(ResumeRules.resumeAfter(ResumeRules.BOOT_COMPLETED, wanted = false))
    assertFalse(ResumeRules.resumeAfter(ResumeRules.MY_PACKAGE_REPLACED, wanted = false))
    assertFalse(ResumeRules.resumeAfter("android.intent.action.LOCKED_BOOT_COMPLETED", wanted = true))
    assertFalse(ResumeRules.resumeAfter(null, wanted = true))
    // The constants are Android's own.
    assertEquals("android.intent.action.BOOT_COMPLETED", ResumeRules.BOOT_COMPLETED)
    assertEquals("android.intent.action.MY_PACKAGE_REPLACED", ResumeRules.MY_PACKAGE_REPLACED)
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
