package io.github.apoorvnema.phonecambridge

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.LocalServerSocket
import android.net.LocalSocket
import android.net.LocalSocketAddress
import android.os.IBinder
import android.util.Log
import org.json.JSONObject
import java.io.EOFException
import java.io.IOException

/**
 * Camera foreground service. Listens on the abstract socket "phonecam_bridge", which the desktop
 * reaches through `adb forward`. It serves one desktop session, then stops itself and releases
 * everything. The desktop starts it again (via StartActivity) on the next Connect.
 */
class CameraService : Service() {
    companion object {
        const val ACTION_STOP = "io.github.apoorvnema.phonecambridge.STOP"
        private const val TAG = "PCB.Service"
        private const val CHANNEL_ID = "streaming"
        private const val NOTIFICATION_ID = 1

        /** Only adb (shell user) and root may connect. Other apps on the phone are refused. */
        private val TRUSTED_UIDS = setOf(0, 2000)
    }

    @Volatile private var running = false
    private var server: LocalServerSocket? = null
    private var serverThread: Thread? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            stopSelf()
            return START_NOT_STICKY
        }
        startForeground(NOTIFICATION_ID, notification(getString(R.string.notif_waiting)),
            ServiceInfo.FOREGROUND_SERVICE_TYPE_CAMERA)
        if (!running) startServer()
        return START_NOT_STICKY
    }

    private fun startServer() {
        val s = try {
            LocalServerSocket(Protocol.SOCKET_NAME)
        } catch (e: IOException) {
            Log.e(TAG, "Cannot listen on ${Protocol.SOCKET_NAME}: ${e.message}")
            stopSelf()
            return
        }
        server = s
        running = true
        serverThread = Thread({ acceptLoop(s) }, "pcb-server").apply { start() }
    }

    private fun acceptLoop(s: LocalServerSocket) {
        while (running) {
            val client = try {
                s.accept()
            } catch (e: IOException) {
                break
            }
            if (!running) {
                client.close()
                break
            }
            val uid = try { client.peerCredentials.uid } catch (_: IOException) { -1 }
            if (uid !in TRUSTED_UIDS) {
                Log.w(TAG, "Refused connection from uid $uid")
                client.close()
                continue
            }
            serve(client)
            // One desktop session per service start: release the camera and the notification.
            break
        }
        stopSelf()
    }

    private fun serve(socket: LocalSocket) {
        val reader = MessageReader(socket.inputStream)
        val writer = MessageWriter(socket.outputStream)
        var streamer: CameraStreamer? = null
        var lastConfig: VideoConfig? = null

        fun sendError(code: String, message: String) {
            try {
                writer.control(JSONObject().put("t", "Error").put("code", code).put("message", message).toString())
            } catch (_: IOException) {
            }
        }

        fun startStreaming(cfg: VideoConfig) {
            streamer?.stop()
            lastConfig = cfg
            streamer = CameraStreamer(this, cfg, writer) { code, msg -> sendError(code, msg) }.also { it.start() }
            updateNotification(getString(R.string.notif_streaming))
        }

        try {
            while (running) {
                val msg = reader.read() as? Incoming.Control ?: continue
                val json = JSONObject(msg.json)
                when (json.optString("t")) {
                    "Hello" -> {
                        val theirs = json.optInt("protocol", -1)
                        if (theirs != Protocol.VERSION) {
                            sendError("protocol_mismatch", "Phone speaks v${Protocol.VERSION}, desktop v$theirs")
                            return
                        }
                        writer.control(
                            JSONObject()
                                .put("t", "HelloAck")
                                .put("protocol", Protocol.VERSION)
                                .put("app_version", appVersion())
                                .put("cameras", CameraCatalog.toJson(this))
                                .toString(),
                        )
                    }
                    "StartVideo" -> startStreaming(
                        VideoConfig(
                            cameraId = json.getString("camera_id"),
                            width = json.getInt("width"),
                            height = json.getInt("height"),
                            fps = json.getInt("fps"),
                            bitrate = json.getInt("bitrate"),
                        ),
                    )
                    "SwitchCamera" -> {
                        val base = lastConfig
                        if (base == null) sendError("not_streaming", "SwitchCamera before StartVideo")
                        else startStreaming(base.copy(cameraId = json.getString("camera_id")))
                    }
                    "StopVideo" -> {
                        streamer?.stop()
                        streamer = null
                        updateNotification(getString(R.string.notif_waiting))
                    }
                    else -> Log.d(TAG, "Ignoring unknown control message: ${json.optString("t")}")
                }
            }
        } catch (e: EOFException) {
            Log.i(TAG, "Desktop disconnected")
        } catch (e: Exception) {
            Log.w(TAG, "Session ended: ${e.message}")
        } finally {
            streamer?.stop()
            try { socket.close() } catch (_: IOException) {}
        }
    }

    private fun appVersion(): String =
        packageManager.getPackageInfo(packageName, 0).versionName ?: "unknown"

    private fun notification(text: String): Notification {
        val nm = getSystemService(NotificationManager::class.java)
        if (nm.getNotificationChannel(CHANNEL_ID) == null) {
            nm.createNotificationChannel(
                NotificationChannel(CHANNEL_ID, getString(R.string.channel_name), NotificationManager.IMPORTANCE_LOW),
            )
        }
        val stop = PendingIntent.getService(
            this, 0,
            Intent(this, CameraService::class.java).setAction(ACTION_STOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        return Notification.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_camera)
            .setContentTitle(getString(R.string.notif_title))
            .setContentText(text)
            .setOngoing(true)
            .addAction(Notification.Action.Builder(null, getString(R.string.notif_stop), stop).build())
            .build()
    }

    private fun updateNotification(text: String) {
        getSystemService(NotificationManager::class.java).notify(NOTIFICATION_ID, notification(text))
    }

    override fun onDestroy() {
        running = false
        // LocalServerSocket.close() does not wake a blocked accept(), so poke it with a connection.
        try {
            LocalSocket().use { it.connect(LocalSocketAddress(Protocol.SOCKET_NAME)) }
        } catch (_: IOException) {
        }
        try { server?.close() } catch (_: IOException) {}
        server = null
        super.onDestroy()
    }
}
