package org.lataris.miner

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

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
}
