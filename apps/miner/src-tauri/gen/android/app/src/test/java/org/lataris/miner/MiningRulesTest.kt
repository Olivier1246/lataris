package org.lataris.miner

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.lataris.miner.MiningRules.CoreAction as G

class MiningRulesTest {
  private fun phone(
    chargingOnly: Boolean = true,
    charging: Boolean = true,
    thermalStatus: Int = 0,
    batteryC: Double? = 31.0,
    batterySaver: Boolean = false,
    heldForHeat: Boolean = false,
  ) = MiningRules.Inputs(chargingOnly, charging, thermalStatus, batteryC, batterySaver, heldForHeat)

  @Test
  fun aCoolChargingPhoneMines() {
    assertEquals(MiningRules.NONE, MiningRules.pauseReason(phone()))
  }

  @Test
  fun byDefaultItWaitsWhileNotCharging_andMinesOnBatteryWhenTheSettingIsOff() {
    assertEquals(MiningRules.NOT_CHARGING, MiningRules.pauseReason(phone(charging = false)))
    assertEquals(MiningRules.NONE, MiningRules.pauseReason(phone(chargingOnly = false, charging = false)))
  }

  @Test
  fun aModerateThermalStatusOrWorseHoldsIt() {
    assertEquals(MiningRules.NONE, MiningRules.pauseReason(phone(thermalStatus = 1)))
    for (status in 2..6) assertEquals("status $status", MiningRules.HOT, MiningRules.pauseReason(phone(thermalStatus = status)))
  }

  @Test
  fun aPhoneWithoutThermalStatusIsJudgedByItsBattery() {
    assertEquals(MiningRules.NONE, MiningRules.pauseReason(phone(thermalStatus = -1, batteryC = 39.9)))
    assertEquals(MiningRules.HOT, MiningRules.pauseReason(phone(thermalStatus = -1, batteryC = 40.0)))
  }

  @Test
  fun aBatteryAtFortyDegreesHoldsItAndOneThatDoesNotSayDoesNot() {
    assertEquals(MiningRules.HOT, MiningRules.pauseReason(phone(batteryC = 40.0)))
    assertEquals(MiningRules.HOT, MiningRules.pauseReason(phone(batteryC = 47.5)))
    assertEquals(MiningRules.NONE, MiningRules.pauseReason(phone(batteryC = null)))
  }

  @Test
  fun afterHeatItGoesOnOnlyOnceTheBatteryIsTwoDegreesUnderTheLine() {
    assertEquals(MiningRules.HOT, MiningRules.pauseReason(phone(batteryC = 39.0, heldForHeat = true)))
    assertEquals(MiningRules.HOT, MiningRules.pauseReason(phone(batteryC = 38.0, heldForHeat = true)))
    assertEquals(MiningRules.NONE, MiningRules.pauseReason(phone(batteryC = 37.9, heldForHeat = true)))
    // A phone that was not held mines up to the line.
    assertEquals(MiningRules.NONE, MiningRules.pauseReason(phone(batteryC = 39.0)))
    // The system's own word has no margin.
    assertEquals(MiningRules.NONE, MiningRules.pauseReason(phone(thermalStatus = 1, batteryC = 30.0, heldForHeat = true)))
  }

  @Test
  fun batterySaverHoldsItEvenOnTheCharger() {
    assertEquals(MiningRules.BATTERY_SAVER, MiningRules.pauseReason(phone(batterySaver = true)))
    assertEquals(MiningRules.BATTERY_SAVER, MiningRules.pauseReason(phone(batterySaver = true, chargingOnly = false)))
  }

  @Test
  fun heatComesBeforeBatterySaverAndBatterySaverBeforeCharging() {
    assertEquals(MiningRules.HOT, MiningRules.pauseReason(phone(thermalStatus = 3, batterySaver = true, charging = false)))
    assertEquals(MiningRules.BATTERY_SAVER, MiningRules.pauseReason(phone(batterySaver = true, charging = false)))
  }

  @Test
  fun theReasonCodesAreTheOnesTheLibraryReads() {
    // src/controller.rs Pause::from_code
    assertEquals(0, MiningRules.NONE)
    assertEquals(1, MiningRules.NOT_CHARGING)
    assertEquals(2, MiningRules.HOT)
    assertEquals(3, MiningRules.BATTERY_SAVER)
    assertEquals(2, MiningRules.THERMAL_MODERATE)
  }

  @Test
  fun bigCoresAreTheOnesNearTheFastest() {
    // 1 + 3 + 4 (a flagship): the prime and the three big cores, not the little ones.
    assertEquals(4, MiningRules.bigCores(listOf(3_300_000L, 3_000_000L, 3_000_000L, 3_000_000L, 2_000_000L, 2_000_000L, 2_000_000L, 2_000_000L)))
    // 2 + 6.
    assertEquals(2, MiningRules.bigCores(listOf(2_800_000L, 2_800_000L, 1_800_000L, 1_800_000L, 1_800_000L, 1_800_000L, 1_800_000L, 1_800_000L)))
    // Four equal cores.
    assertEquals(4, MiningRules.bigCores(listOf(2_000_000L, 2_000_000L, 2_000_000L, 2_000_000L)))
    assertEquals(0, MiningRules.bigCores(emptyList()))
    assertEquals(0, MiningRules.bigCores(listOf(0L, 0L)))
  }

  @Test
  fun threadsAreTheBigCoresOrHalfTheCoresAndNeverFewerThanOne() {
    assertEquals(4, MiningRules.maxThreads(4, 8))
    assertEquals(4, MiningRules.maxThreads(0, 8))
    assertEquals(1, MiningRules.maxThreads(0, 1))
    assertEquals(1, MiningRules.maxThreads(0, 2))
  }

  @Test
  fun aRateIsWrittenInHashesAndTheirThousands() {
    assertEquals("0 H/s", MiningRules.rate(0.0))
    assertEquals("87 H/s", MiningRules.rate(87.2))
    assertEquals("1.50 kH/s", MiningRules.rate(1500.0))
    assertEquals("2.40 MH/s", MiningRules.rate(2_400_000.0))
    assertEquals("1,50 kH/s", MiningRules.rate(1500.0, ','))
    assertTrue(MiningRules.rate(999.4).endsWith(" H/s"))
    assertFalse(MiningRules.rate(1000.0).endsWith(" H/s"))
  }

  @Test
  fun aRunsFirstCheckAlwaysReportsEvenWhenThereIsNoReason() {
    // A new run has told the library nothing; "no reason" must still be said, so a pause left by an earlier run is cleared.
    assertTrue(MiningRules.report(MiningRules.UNREPORTED, MiningRules.NONE))
    assertTrue(MiningRules.report(MiningRules.UNREPORTED, MiningRules.NOT_CHARGING))
    // After that only a change reports.
    assertFalse(MiningRules.report(MiningRules.NONE, MiningRules.NONE))
    assertTrue(MiningRules.report(MiningRules.NONE, MiningRules.HOT))
  }

  @Test
  fun theWakeLockIsHeldOnlyWhileTheMinerWorksAndThePhoneLetsItGo() {
    // 1 starting, 2 reading headers, 3 hashing.
    for (state in 1..3) assertTrue(MiningRules.wantsWakeLock(MiningRules.NONE, state))
    // Stopped, held by the phone, failed or any other state: not held.
    for (state in listOf(0, 4, 5, 6)) assertFalse(MiningRules.wantsWakeLock(MiningRules.NONE, state))
    // A reason to wait releases it, whatever the library says.
    for (reason in listOf(MiningRules.NOT_CHARGING, MiningRules.HOT, MiningRules.BATTERY_SAVER)) {
      assertFalse(MiningRules.wantsWakeLock(reason, 3))
    }
    assertFalse(MiningRules.wantsWakeLock(MiningRules.UNREPORTED, 3))
  }

  @Test
  fun theCoreStartsOnlyWithNoReasonToWait_atOnceAtTheStartOfARun() {
    val g = MiningRules.CoreGate()
    assertEquals(G.START, g.step(0, MiningRules.NONE, coreUp = false))
    val h = MiningRules.CoreGate()
    // A run that begins off the charger (after a boot too): no core at all while it waits.
    for (t in 0L..600_000L step 5_000L) assertEquals(G.NOTHING, h.step(t, MiningRules.NOT_CHARGING, coreUp = false))
    // The charger: the core starts once it has been connected for 15 s.
    assertEquals(G.NOTHING, h.step(600_000, MiningRules.NONE, false))
    assertEquals(G.NOTHING, h.step(610_000, MiningRules.NONE, false))
    assertEquals(G.START, h.step(615_000, MiningRules.NONE, false))
  }

  @Test
  fun notChargingOrBatterySaverEndsTheCoreAfterHalfAMinute_heatAfterFiveMinutes() {
    for ((reason, after) in listOf(MiningRules.NOT_CHARGING to 30_000L, MiningRules.BATTERY_SAVER to 30_000L, MiningRules.HOT to 300_000L)) {
      val g = MiningRules.CoreGate()
      assertEquals(G.START, g.step(0, MiningRules.NONE, false))
      assertEquals(G.NOTHING, g.step(1_000, reason, true))
      assertEquals(G.NOTHING, g.step(after, reason, true))
      assertEquals("$reason", G.IDLE, g.step(1_000 + after, reason, true))
    }
  }

  @Test
  fun aLooseChargerNeverEndsNorFlapsTheCore() {
    val g = MiningRules.CoreGate()
    assertEquals(G.START, g.step(0, MiningRules.NONE, false))
    // Out and in every 10 s for ten minutes: the core is paused and resumed (by the reason), never ended.
    for (t in 10_000L..600_000L step 10_000L) {
      val reason = if ((t / 10_000L) % 2 == 1L) MiningRules.NOT_CHARGING else MiningRules.NONE
      assertEquals("at $t", G.NOTHING, g.step(t, reason, coreUp = true))
    }
    // With no core (after a long wait), a charger that comes and goes every 10 s never starts one.
    val h = MiningRules.CoreGate()
    h.step(0, MiningRules.NOT_CHARGING, false)
    for (t in 10_000L..300_000L step 10_000L) {
      val reason = if ((t / 10_000L) % 2 == 1L) MiningRules.NONE else MiningRules.NOT_CHARGING
      assertEquals("at $t", G.NOTHING, h.step(t, reason, coreUp = false))
    }
  }

  @Test
  fun theWakeLockWhileStartingIsBounded_thenTakenBrieflyNowAndThen() {
    val starting = MiningRules.STATE_STARTING
    assertTrue(MiningRules.wakeLock(MiningRules.NONE, starting, 0, false))
    assertTrue(MiningRules.wakeLock(MiningRules.NONE, starting, 179_999, false))
    assertFalse(MiningRules.wakeLock(MiningRules.NONE, starting, 180_000 + 60_000, false))
    assertFalse(MiningRules.wakeLock(MiningRules.NONE, starting, 180_000 + 899_999, false))
    assertTrue("again for a minute every 15", MiningRules.wakeLock(MiningRules.NONE, starting, 180_000 + 900_000, false))
    // Mining, however long: held.
    assertTrue(MiningRules.wakeLock(MiningRules.NONE, 3, 10_000_000, false))
    // Waiting for the charger: never.
    assertFalse(MiningRules.wakeLock(MiningRules.NOT_CHARGING, starting, 0, false))
  }

  @Test
  fun aCrashPauseHoldsTheWakeLockOnlyWhileThePhoneLetsTheMinerGo() {
    assertTrue(MiningRules.wakeLock(MiningRules.NONE, 0, 0, crashPause = true))
    assertFalse(MiningRules.wakeLock(MiningRules.NOT_CHARGING, 0, 0, crashPause = true))
    assertFalse(MiningRules.wakeLock(MiningRules.HOT, 1, 0, crashPause = true))
  }

  @Test
  fun aHeldCoreSaysWhenItIsDueToEnd_soTheServiceCanWakeForIt() {
    val g = MiningRules.CoreGate()
    g.step(0, MiningRules.NONE, false)
    assertEquals(null, g.idleDueIn(1_000, MiningRules.NONE, true))
    g.step(1_000, MiningRules.NOT_CHARGING, true)
    assertEquals(30_000L, g.idleDueIn(1_000, MiningRules.NOT_CHARGING, true))
    assertEquals(10_000L, g.idleDueIn(21_000, MiningRules.NOT_CHARGING, true))
    assertEquals(0L, g.idleDueIn(40_000, MiningRules.NOT_CHARGING, true))
    assertEquals(G.IDLE, g.step(31_000, MiningRules.NOT_CHARGING, true))
    assertEquals(null, g.idleDueIn(31_000, MiningRules.NOT_CHARGING, false))
  }

  @Test
  fun heatWithTheScreenOffEndsTheCoreAtOnce_withTheScreenOnAfterFiveMinutes() {
    val g = MiningRules.CoreGate()
    g.step(0, MiningRules.NONE, false)
    assertEquals(G.IDLE, g.step(1_000, MiningRules.HOT, coreUp = true, screenOn = false))
    val h = MiningRules.CoreGate()
    h.step(0, MiningRules.NONE, false)
    assertEquals(G.NOTHING, h.step(1_000, MiningRules.HOT, coreUp = true, screenOn = true))
    assertEquals(300_000L, h.idleDueIn(1_000, MiningRules.HOT, true))
  }

  @Test
  fun withNotificationsOffMiningStopsOnceTheWindowIsGone() {
    assertFalse(ResumeRules.outOfSight(notificationsVisible = true, sinceWindowMs = 10_000_000))
    assertFalse(ResumeRules.outOfSight(notificationsVisible = false, sinceWindowMs = 2_000))
    assertTrue(ResumeRules.outOfSight(notificationsVisible = false, sinceWindowMs = 15_001))
  }
}
