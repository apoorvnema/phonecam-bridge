package io.github.apoorvnema.phonecambridge

import android.content.Context
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraManager
import android.media.MediaCodec
import android.util.Range
import android.util.Size
import org.json.JSONArray
import org.json.JSONObject

/** Answers "which cameras exist, and what can they do?" for the HelloAck message. */
object CameraCatalog {
    /** Webcam output is capped at 1080p; bigger sizes only cost bandwidth. */
    private const val MAX_W = 1920
    private const val MAX_H = 1080

    fun manager(ctx: Context): CameraManager =
        ctx.getSystemService(Context.CAMERA_SERVICE) as CameraManager

    fun facing(ch: CameraCharacteristics): String =
        when (ch.get(CameraCharacteristics.LENS_FACING)) {
            CameraCharacteristics.LENS_FACING_FRONT -> "front"
            CameraCharacteristics.LENS_FACING_BACK -> "back"
            else -> "external"
        }

    fun encoderSizes(ch: CameraCharacteristics): List<Size> {
        val map = ch.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP) ?: return emptyList()
        return map.getOutputSizes(MediaCodec::class.java)
            .orEmpty()
            .filter { it.width <= MAX_W && it.height <= MAX_H }
            .sortedByDescending { it.width * it.height }
    }

    fun toJson(ctx: Context): JSONArray {
        val mgr = manager(ctx)
        val out = JSONArray()
        for (id in mgr.cameraIdList) {
            val ch = mgr.getCameraCharacteristics(id)
            val fpsRanges = ch.get(CameraCharacteristics.CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES).orEmpty()
            out.put(
                JSONObject()
                    .put("id", id)
                    .put("facing", facing(ch))
                    .put("sizes", JSONArray(encoderSizes(ch).map { "${it.width}x${it.height}" }))
                    .put("fps", JSONArray(fpsRanges.map { it.upper }.distinct().sorted()))
                    .put("sensor_orientation", ch.get(CameraCharacteristics.SENSOR_ORIENTATION) ?: 0),
            )
        }
        return out
    }

    /** Exact match if supported; otherwise the largest size not bigger than requested, preferring 16:9. */
    fun chooseSize(sizes: List<Size>, w: Int, h: Int): Size? {
        sizes.firstOrNull { it.width == w && it.height == h }?.let { return it }
        val fits = sizes.filter { it.width <= w && it.height <= h }
        val wide = fits.filter { it.width * 9 == it.height * 16 }
        return wide.maxByOrNull { it.width * it.height }
            ?: fits.maxByOrNull { it.width * it.height }
            ?: sizes.minByOrNull { it.width * it.height }
    }

    /** Prefer a fixed range [fps, fps]; then any range topping out at fps; then the highest range. */
    fun chooseFpsRange(ch: CameraCharacteristics, fps: Int): Range<Int>? {
        val ranges = ch.get(CameraCharacteristics.CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES).orEmpty()
        return ranges.firstOrNull { it.lower == fps && it.upper == fps }
            ?: ranges.filter { it.upper == fps }.maxByOrNull { it.lower }
            ?: ranges.filter { it.upper <= fps }.maxByOrNull { it.upper }
            ?: ranges.maxByOrNull { it.upper }
    }
}
