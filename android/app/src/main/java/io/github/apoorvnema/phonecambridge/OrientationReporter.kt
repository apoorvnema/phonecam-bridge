package io.github.apoorvnema.phonecambridge

import android.content.Context
import android.hardware.SensorManager
import android.view.OrientationEventListener
import org.json.JSONObject
import java.io.IOException
import java.util.concurrent.Executors

/**
 * Tells the desktop how the phone is held (0, 90, 180 or 270 degrees, as OrientationEventListener
 * reports it), so the desktop can rotate the picture upright. Sends only on change. Active only
 * while streaming, so it costs nothing when the camera is off.
 */
class OrientationReporter(context: Context, private val writer: MessageWriter) {
    private val sender = Executors.newSingleThreadExecutor()
    @Volatile private var last = -1

    private val listener = object : OrientationEventListener(context, SensorManager.SENSOR_DELAY_NORMAL) {
        override fun onOrientationChanged(orientation: Int) {
            if (orientation == ORIENTATION_UNKNOWN) return
            val quantized = quantize(orientation, last)
            if (quantized == last) return
            last = quantized
            sender.execute {
                try {
                    writer.control(JSONObject().put("t", "Orientation").put("degrees", quantized).toString())
                } catch (_: IOException) {
                }
            }
        }
    }

    fun start() {
        last = -1
        if (listener.canDetectOrientation()) listener.enable()
    }

    fun stop() = listener.disable()

    fun close() {
        stop()
        sender.shutdown()
    }

    companion object {
        /**
         * Rounds to the nearest quarter turn. Near a boundary (within 15 degrees of 45°) the
         * previous value is kept, so a phone held at an angle doesn't flip back and forth.
         */
        fun quantize(degrees: Int, previous: Int): Int {
            val d = ((degrees % 360) + 360) % 360
            val nearest = ((d + 45) / 90 * 90) % 360
            if (previous < 0) return nearest
            val distanceToEdge = Math.abs(((d % 90) - 45))
            return if (distanceToEdge < 15) previous else nearest
        }
    }
}
