package us.disasm.agentix.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PlaudAdvertisementTest {
    private val advertisement = byteArrayOf(
        2, 0x78, 3, 4, 0x56, 0x5f, 0, 0, 5,
        0x88.toByte(), 0x80.toByte(), 0, 0, 1, 0, 0, 0, 0, 10, 0, 1, 1,
    )

    @Test
    fun decodesDocumentedAdvertisementHeaderWithoutPublishingSerial() {
        val report = PlaudAdvertisement.diagnostic(advertisement)
        assertTrue(report.contains("Advertised firmware: V0095 (numeric 95)"))
        assertTrue(report.contains("Advertised protocol: 10 (not authenticated)"))
        assertTrue(report.contains("Project/version prefix: 02 78 03 04 56 5f 00 00\n"))
        assertFalse(report.contains("88 80"))
        assertFalse(report.contains("8880000001"))
        assertTrue(PlaudAdvertisement.diagnostic(advertisement, 0x0046).contains("Advertised firmware: V0095"))
        assertTrue(PlaudAdvertisement.diagnostic(advertisement, 0x1234).contains("unsupported manufacturer"))
    }

    @Test
    fun keepsFirmwareAndProtocolDistinctForNewerAndOtherProjects() {
        val newer = advertisement.copyOf().also {
            it[4] = 'T'.code.toByte(); it[5] = 7; it[6] = 2; it[7] = 1
            it[18] = 20
        }
        val report = PlaudAdvertisement.diagnostic(newer)
        assertTrue(report.contains("Advertised firmware: T66055"))
        assertTrue(report.contains("Advertised protocol: 20"))
        val other = advertisement.copyOf().also { it[1] = 0x70; it[15] = 7 }
        assertTrue(PlaudAdvertisement.diagnostic(other).contains("Advertised protocol: 7"))
    }

    @Test
    fun truncationNeverGuessesMissingFirmwareOrProtocol() {
        for (size in advertisement.indices) {
            val report = PlaudAdvertisement.diagnostic(advertisement.copyOf(size))
            if (size < 14) assertTrue(report.contains("Advertised firmware: unavailable"))
            if (size < 20) assertFalse(report.contains("Advertised protocol: 10"))
            assertFalse(report.contains("88 80"))
        }
        assertTrue(PlaudAdvertisement.diagnostic(null).contains("not present"))
    }

    @Test
    fun unsupportedLengthsProjectsTypesAndOversizedDataAreRedacted() {
        val cases = listOf(
            advertisement.copyOf().also { it[0] = 1 },
            advertisement.copyOf().also { it[1] = 1 },
            advertisement.copyOf().also { it[3] = 0 },
            advertisement.copyOf().also { it[3] = 127 },
            advertisement.copyOf().also { it[4] = 10 },
            advertisement.copyOf().also { it[8] = -1 },
            advertisement.copyOf(513),
        )
        cases.forEach {
            val report = PlaudAdvertisement.diagnostic(it)
            assertTrue(report.contains("Advertised firmware: unavailable"))
            assertFalse(report.contains("Project/version prefix:"))
        }
    }

    @Test
    fun doesNotReadProtocolInsideLongSerialNumbers() {
        val raw = advertisement.copyOf(32).also { it[8] = 12 }
        val report = PlaudAdvertisement.diagnostic(raw)
        assertTrue(report.contains("Advertised firmware: V0095"))
        assertTrue(report.contains("Advertised protocol: unavailable"))
        assertFalse(report.contains("88 80"))
    }

    @Test
    fun serialIdentityIgnoresFirmwareAndFlagsButSeparatesRecorders() {
        val identity = PlaudAdvertisement.identity(advertisement)
        assertTrue(checkNotNull(identity).matches(Regex("serial:[0-9a-f]{32}")))
        val updated = advertisement.copyOf().also { it[5] = 96; it[18] = 20; it[21] = 0 }
        assertEquals(identity, PlaudAdvertisement.identity(updated, 0x0046))
        val another = advertisement.copyOf().also { it[9] = 1 }
        assertFalse(identity == PlaudAdvertisement.identity(another))
        assertFalse(checkNotNull(PlaudAdvertisement.identity(another)).contains("8880000001"))
    }

    @Test
    fun invalidAdvertisementsCannotProvideStableIdentity() {
        assertNull(PlaudAdvertisement.identity(null))
        for (size in 0..13) assertNull(PlaudAdvertisement.identity(advertisement.copyOf(size)))
        for (sentinel in listOf(0.toByte(), (-1).toByte())) {
            val raw = advertisement.copyOf().also { for (at in 9..13) it[at] = sentinel }
            assertNull(PlaudAdvertisement.identity(raw))
        }
        assertNull(PlaudAdvertisement.identity(advertisement.copyOf().also { it[8] = 127 }))
        assertNull(PlaudAdvertisement.identity(advertisement, 0x1234))
    }

    @Test
    fun readsUnsignedLittleEndianProjectCodeFromPayload() {
        assertEquals(888, PlaudAdvertisement.projectCode(byteArrayOf(0, 0x78, 0x03)))
        assertEquals(65535, PlaudAdvertisement.projectCode(byteArrayOf(0, -1, -1)))
    }

    @Test
    fun toleratesMissingAndTruncatedPayloads() {
        assertNull(PlaudAdvertisement.projectCode(null))
        for (size in 0..2) assertNull(PlaudAdvertisement.projectCode(ByteArray(size)))
        assertFalse(PlaudAdvertisement.matches(null, null))
        assertFalse(PlaudAdvertisement.matches("Other recorder", byteArrayOf(0, 1, 2)))
    }

    @Test
    fun discoversByNameOrValidatedLayoutWithoutClaimingModelCompatibility() {
        assertTrue(PlaudAdvertisement.matches("PLAUD_NOTE", null))
        assertTrue(PlaudAdvertisement.matches("Plaud1234", byteArrayOf(0)))
        assertTrue(PlaudAdvertisement.matches(null, advertisement))
        assertFalse(PlaudAdvertisement.matches(null, byteArrayOf(0, 0x78, 0x03)))
        assertFalse(PlaudAdvertisement.matches(null, advertisement, 0x1234))
    }

    @Test
    fun selectsActualRealtekDataAndPrefersValidatedLayouts() {
        val realtek = 0x005d
        assertEquals(realtek, PlaudAdvertisement.selectManufacturer(mapOf(realtek to advertisement)))
        assertEquals(realtek, PlaudAdvertisement.selectManufacturer(mapOf(0x0059 to byteArrayOf(1), realtek to advertisement)))
        assertEquals(0x1234, PlaudAdvertisement.selectManufacturer(mapOf(0x1234 to byteArrayOf(1))))
        assertNull(PlaudAdvertisement.selectManufacturer(emptyMap()))
        assertTrue(PlaudAdvertisement.diagnostic(advertisement, realtek).contains("Manufacturer 0x005d:"))
        assertEquals(PlaudAdvertisement.identity(advertisement), PlaudAdvertisement.identity(advertisement, realtek))
    }

    @Test
    fun reportsNameOnlyEvidenceWithoutPretendingUnknownRealtekDataIsPlaud() {
        val unknown = byteArrayOf(7, 8, 9, 10)
        assertTrue(PlaudAdvertisement.discoveryEvidence("PLAUD candidate", unknown, 0x005d).contains("name starts with PLAUD only"))
        assertTrue(PlaudAdvertisement.discoveryEvidence(null, advertisement, 0x005d).contains("physical device not verified"))
        assertTrue(PlaudAdvertisement.diagnostic(unknown, 0x005d).contains("Advertised firmware: unavailable"))
        assertNull(PlaudAdvertisement.identity(unknown, 0x005d))
        assertFalse(PlaudAdvertisement.matches(null, unknown, 0x005d))
    }

    @Test
    fun fullExportIncludesExplicitRawDataWithinBoundsWhileNormalReportRemainsRedacted() {
        val full = PlaudAdvertisement.fullManufacturerReport(mapOf(0x005d to advertisement))
        assertTrue(full.contains("Manufacturer 0x005d:"))
        assertTrue(full.contains("88 80 00 00 01"))
        assertFalse(PlaudAdvertisement.diagnostic(advertisement, 0x005d).contains("88 80 00 00 01"))
        val bounded = PlaudAdvertisement.fullManufacturerReport((1..12).associateWith { ByteArray(513) })
        assertEquals(8, Regex("Manufacturer 0x").findAll(bounded).count())
        assertEquals(8, Regex("truncated at512bytes").findAll(bounded).count())
        assertEquals("No manufacturer data present", PlaudAdvertisement.fullManufacturerReport(emptyMap()))
    }
}
