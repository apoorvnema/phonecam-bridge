package io.github.apoorvnema.phonecambridge

import org.junit.Assert.assertEquals
import org.junit.Test

class OrientationReporterTest {
    @Test
    fun roundsToQuarterTurns() {
        assertEquals(0, OrientationReporter.quantize(10, -1))
        assertEquals(90, OrientationReporter.quantize(80, -1))
        assertEquals(180, OrientationReporter.quantize(200, -1))
        assertEquals(270, OrientationReporter.quantize(260, -1))
        assertEquals(0, OrientationReporter.quantize(350, -1))
    }

    @Test
    fun keepsPreviousNearTheBoundary() {
        assertEquals(0, OrientationReporter.quantize(50, 0))
        assertEquals(90, OrientationReporter.quantize(40, 90))
        assertEquals(90, OrientationReporter.quantize(65, 0))
        assertEquals(0, OrientationReporter.quantize(25, 90))
    }
}
