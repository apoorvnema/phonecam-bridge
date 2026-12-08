package io.github.apoorvnema.phonecambridge

import android.app.Activity
import android.content.Intent
import android.os.Handler
import android.os.Looper

/**
 * Invisible activity launched by the desktop with `adb shell am start`.
 *
 * Android 11+ only lets a camera foreground service use the camera if it was started while the
 * app was in the foreground. Starting it from a resumed activity satisfies that rule. We then
 * close shortly after, leaving only the service (and its notification) running.
 */
class StartActivity : Activity() {
    override fun onResume() {
        super.onResume()
        startForegroundService(Intent(this, CameraService::class.java))
        Handler(Looper.getMainLooper()).postDelayed({ finish() }, 300)
    }
}
