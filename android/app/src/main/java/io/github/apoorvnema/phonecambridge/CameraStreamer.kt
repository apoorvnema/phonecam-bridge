package io.github.apoorvnema.phonecambridge

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CaptureRequest
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.os.Handler
import android.os.HandlerThread
import android.util.Log
import android.view.Surface
import org.json.JSONObject
import java.io.IOException

data class VideoConfig(val cameraId: String, val width: Int, val height: Int, val fps: Int, val bitrate: Int)

/**
 * One camera -> H.264 pipeline: Camera2 renders into the encoder's input Surface, and a drain
 * thread sends each encoded packet to the desktop. Frames never touch the disk.
 *
 * [onFatal] is called at most once, with a protocol error code, when the pipeline can't continue.
 */
class CameraStreamer(
    private val ctx: Context,
    private val cfg: VideoConfig,
    private val writer: MessageWriter,
    private val onFatal: (code: String, message: String) -> Unit,
) {
    private val tag = "PCB.Streamer"
    private val cameraThread = HandlerThread("pcb-camera").apply { start() }
    private val handler = Handler(cameraThread.looper)

    private var codec: MediaCodec? = null
    private var inputSurface: Surface? = null
    private var camera: CameraDevice? = null
    private var session: CameraCaptureSession? = null
    private var drainThread: Thread? = null

    @Volatile private var stopped = false
    @Volatile private var failed = false

    @SuppressLint("MissingPermission") // checked explicitly below
    fun start() {
        if (ctx.checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
            fail("camera_denied", "CAMERA permission not granted")
            return
        }
        val mgr = CameraCatalog.manager(ctx)
        val ch = try {
            mgr.getCameraCharacteristics(cfg.cameraId)
        } catch (e: Exception) {
            fail("camera_not_found", "No camera with id ${cfg.cameraId}")
            return
        }
        val size = CameraCatalog.chooseSize(CameraCatalog.encoderSizes(ch), cfg.width, cfg.height)
        if (size == null) {
            fail("camera_error", "Camera ${cfg.cameraId} has no encoder-compatible sizes")
            return
        }
        val fpsRange = CameraCatalog.chooseFpsRange(ch, cfg.fps)
        val fps = fpsRange?.upper ?: cfg.fps

        try {
            startEncoder(size.width, size.height, fps)
        } catch (e: Exception) {
            fail("encoder_failed", "Encoder setup failed: ${e.message}")
            return
        }

        writer.control(
            JSONObject()
                .put("t", "StreamInfo")
                .put("width", size.width)
                .put("height", size.height)
                .put("rotation", ch.get(android.hardware.camera2.CameraCharacteristics.SENSOR_ORIENTATION) ?: 0)
                .put("facing", CameraCatalog.facing(ch))
                .toString(),
        )

        try {
            mgr.openCamera(cfg.cameraId, object : CameraDevice.StateCallback() {
                override fun onOpened(device: CameraDevice) {
                    if (stopped) {
                        device.close()
                        return
                    }
                    camera = device
                    startSession(device, fpsRange)
                }

                override fun onDisconnected(device: CameraDevice) {
                    device.close()
                    fail("camera_busy", "Camera was taken by another app")
                }

                override fun onError(device: CameraDevice, error: Int) {
                    device.close()
                    val code = when (error) {
                        ERROR_CAMERA_IN_USE, ERROR_MAX_CAMERAS_IN_USE -> "camera_busy"
                        ERROR_CAMERA_DISABLED -> "camera_denied"
                        else -> "camera_error"
                    }
                    fail(code, "Camera error $error")
                }
            }, handler)
        } catch (e: Exception) {
            fail("camera_error", "openCamera failed: ${e.message}")
        }
    }

    private fun startEncoder(w: Int, h: Int, fps: Int) {
        val format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, w, h).apply {
            setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
            setInteger(MediaFormat.KEY_BIT_RATE, cfg.bitrate)
            setInteger(MediaFormat.KEY_FRAME_RATE, fps)
            setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 2)
            setInteger(MediaFormat.KEY_PRIORITY, 0) // realtime
            // Keep frames flowing even when the scene is static, so the desktop can tell
            // "still image" apart from "connection lost".
            setLong(MediaFormat.KEY_REPEAT_PREVIOUS_FRAME_AFTER, 100_000L)
        }
        val c = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
        c.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
        inputSurface = c.createInputSurface()
        c.start()
        codec = c
        drainThread = Thread({ drainLoop(c) }, "pcb-encoder").apply { start() }
    }

    @Suppress("DEPRECATION") // createCaptureSession(List, ...) is the simplest API that exists on Android 10.
    private fun startSession(device: CameraDevice, fpsRange: android.util.Range<Int>?) {
        val surface = inputSurface ?: return
        try {
            device.createCaptureSession(listOf(surface), object : CameraCaptureSession.StateCallback() {
                override fun onConfigured(s: CameraCaptureSession) {
                    if (stopped) {
                        s.close()
                        return
                    }
                    session = s
                    val req = device.createCaptureRequest(CameraDevice.TEMPLATE_RECORD).apply {
                        addTarget(surface)
                        if (fpsRange != null) set(CaptureRequest.CONTROL_AE_TARGET_FPS_RANGE, fpsRange)
                    }
                    try {
                        s.setRepeatingRequest(req.build(), null, handler)
                    } catch (e: Exception) {
                        fail("camera_error", "setRepeatingRequest failed: ${e.message}")
                    }
                }

                override fun onConfigureFailed(s: CameraCaptureSession) {
                    fail("camera_error", "Capture session configuration failed")
                }
            }, handler)
        } catch (e: Exception) {
            fail("camera_error", "createCaptureSession failed: ${e.message}")
        }
    }

    private fun drainLoop(c: MediaCodec) {
        val info = MediaCodec.BufferInfo()
        while (!stopped) {
            val index = try {
                c.dequeueOutputBuffer(info, 100_000L)
            } catch (e: IllegalStateException) {
                break // codec released during stop()
            }
            if (index < 0) continue
            try {
                if (info.size > 0) {
                    val buf = c.getOutputBuffer(index) ?: continue
                    buf.position(info.offset)
                    buf.limit(info.offset + info.size)
                    var flags = 0
                    if (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0) flags = flags or Protocol.FLAG_CONFIG
                    if (info.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME != 0) flags = flags or Protocol.FLAG_KEYFRAME
                    writer.video(flags, info.presentationTimeUs, buf)
                }
            } catch (e: IOException) {
                Log.i(tag, "Desktop went away: ${e.message}")
                stopped = true
            } finally {
                try {
                    c.releaseOutputBuffer(index, false)
                } catch (_: IllegalStateException) {
                }
            }
            if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) break
        }
    }

    private fun fail(code: String, message: String) {
        Log.w(tag, "$code: $message")
        if (failed || stopped) return
        failed = true
        onFatal(code, message)
    }

    /** Releases the camera and encoder. Safe to call more than once and from any thread. */
    fun stop() {
        if (stopped && codec == null && camera == null) return
        stopped = true
        try { session?.close() } catch (_: Exception) {}
        try { camera?.close() } catch (_: Exception) {}
        session = null
        camera = null
        drainThread?.join(1000)
        drainThread = null
        codec?.let {
            try { it.stop() } catch (_: Exception) {}
            try { it.release() } catch (_: Exception) {}
        }
        codec = null
        inputSurface?.release()
        inputSurface = null
        cameraThread.quitSafely()
    }
}
