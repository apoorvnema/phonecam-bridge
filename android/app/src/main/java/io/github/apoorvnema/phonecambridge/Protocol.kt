package io.github.apoorvnema.phonecambridge

import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.nio.ByteBuffer

/**
 * Desktop <-> phone wire protocol v2. Spec: docs/platforms/android.md.
 *
 * Every message: [type: u8][length: u32 big-endian][payload].
 * Control payload: UTF-8 JSON with a "t" field naming the message.
 * Video payload:   [flags: u8][pts_us: u64 big-endian][H.264 Annex-B bytes].
 *
 * Keep in sync with crates/stream/src/protocol.rs and bump VERSION on any change.
 */
object Protocol {
    const val VERSION = 2
    const val SOCKET_NAME = "phonecam_bridge"

    const val TYPE_CONTROL = 0x01
    const val TYPE_VIDEO = 0x02

    const val FLAG_CONFIG = 0x01
    const val FLAG_KEYFRAME = 0x02

    /** Control messages are small; anything bigger is a broken or hostile peer. */
    const val MAX_CONTROL_LEN = 64 * 1024

    /** Error code sent when the user taps Stop in the notification: the desktop must not reconnect. */
    const val ERROR_STOPPED_BY_USER = "stopped_by_user"
}

sealed class Incoming {
    data class Control(val json: String) : Incoming()

    /** A message type this version doesn't understand. It is skipped, not treated as an error. */
    data class Unknown(val type: Int) : Incoming()
}

class MessageReader(input: InputStream) {
    private val input = DataInputStream(BufferedInputStream(input))

    /** Blocks until a whole message arrives. Throws [java.io.EOFException] when the peer closes. */
    fun read(): Incoming {
        val type = input.readUnsignedByte()
        val len = input.readInt()
        if (len < 0 || len > Protocol.MAX_CONTROL_LEN) throw IOException("message too long: $len")
        val payload = ByteArray(len)
        input.readFully(payload)
        return if (type == Protocol.TYPE_CONTROL) {
            Incoming.Control(String(payload, Charsets.UTF_8))
        } else {
            Incoming.Unknown(type)
        }
    }
}

/** Thread-safe: the socket thread sends control messages while the encoder thread sends video. */
class MessageWriter(output: OutputStream) {
    private val out = DataOutputStream(BufferedOutputStream(output, 256 * 1024))
    private var scratch = ByteArray(256 * 1024)

    @Synchronized
    fun control(json: String) {
        val bytes = json.toByteArray(Charsets.UTF_8)
        out.writeByte(Protocol.TYPE_CONTROL)
        out.writeInt(bytes.size)
        out.write(bytes)
        out.flush()
    }

    /** Writes the bytes between [data]'s position and limit. */
    @Synchronized
    fun video(flags: Int, ptsUs: Long, data: ByteBuffer) {
        val size = data.remaining()
        if (scratch.size < size) scratch = ByteArray(size)
        data.get(scratch, 0, size)
        out.writeByte(Protocol.TYPE_VIDEO)
        out.writeInt(1 + 8 + size)
        out.writeByte(flags)
        out.writeLong(ptsUs)
        out.write(scratch, 0, size)
        out.flush()
    }
}
