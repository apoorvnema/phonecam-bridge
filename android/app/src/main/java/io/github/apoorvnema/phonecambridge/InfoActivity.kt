package io.github.apoorvnema.phonecambridge

import android.app.Activity
import android.os.Bundle
import android.widget.TextView

/** Shown only if the user opens the app from the launcher. It explains that the PC controls the app. */
class InfoActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val pad = (24 * resources.displayMetrics.density).toInt()
        setContentView(
            TextView(this).apply {
                text = getString(R.string.info_text)
                textSize = 16f
                setPadding(pad, pad, pad, pad)
            },
        )
    }
}
