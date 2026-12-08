package io.github.apoorvnema.phonecambridge

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.EOFException
import java.io.IOException
import java.nio.ByteBuffer

class ProtocolTest {
    @Test
    fun controlRoundTrip() {
        val buf = ByteArrayOutputStream()
        MessageWriter(buf).control("""{"t":"Hello","protocol":1}""")
        val msg = MessageReader(ByteArrayInputStream(buf.toByteArray())).read()
        assertEquals(Incoming.Control("""{"t":"Hello","protocol":1}"""), msg)
    }

    @Test
    fun videoFramingMatchesSpec() {
        val buf = ByteArrayOutputStream()
        val payload = byteArrayOf(0, 0, 0, 1, 0x67, 0x42)
        val bb = ByteBuffer.wrap(byteArrayOf(9, 9) + payload)
        bb.position(2) // only position..limit must be written
        MessageWriter(buf).video(Protocol.FLAG_CONFIG, 0x0102030405060708L, bb)

        val expected = byteArrayOf(
            0x02, // type
            0, 0, 0, (1 + 8 + payload.size).toByte(), // length
            0x01, // flags
            1, 2, 3, 4, 5, 6, 7, 8, // pts
        ) + payload
        assertArrayEquals(expected, buf.toByteArray())
    }

    @Test
    fun unknownTypesAreSkippedNotFatal() {
        val bytes = byteArrayOf(0x7F, 0, 0, 0, 2, 1, 2)
        assertEquals(Incoming.Unknown(0x7F), MessageReader(ByteArrayInputStream(bytes)).read())
    }

    @Test(expected = IOException::class)
    fun oversizedMessagesAreRejected() {
        val bytes = byteArrayOf(0x01, 0x7F, 0, 0, 0)
        MessageReader(ByteArrayInputStream(bytes)).read()
    }

    @Test(expected = EOFException::class)
    fun closedStreamThrowsEof() {
        MessageReader(ByteArrayInputStream(ByteArray(0))).read()
    }
}
