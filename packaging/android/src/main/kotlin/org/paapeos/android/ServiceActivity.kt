package org.paapeos.android

import android.graphics.Color
import android.os.Bundle
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.webkit.WebView
import android.widget.Button
import android.widget.LinearLayout

// The screen of a service the server declares. The client's bar is a native
// view above the web view, in a vertical layout, so the page begins under it
// and is as high as what is left: the service's own page neither covers the
// bar nor can remove it.
class ServiceActivity : WryActivity() {
    private var back: Button? = null
    private var close: Button? = null
    private var backLabel = ""
    private var closeLabel = ""

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val content = findViewById<ViewGroup>(android.R.id.content) ?: return
        val webView = findWebView(content) ?: return
        (webView.parent as? ViewGroup)?.removeView(webView)

        val column = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
        }
        val bar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setBackgroundColor(Color.rgb(0x11, 0x13, 0x18))
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                dp(44),
            )
        }
        back = barButton { finish() }
        close = barButton { finish() }
        bar.addView(back)
        bar.addView(View(this).apply {
            layoutParams = LinearLayout.LayoutParams(
                0,
                ViewGroup.LayoutParams.MATCH_PARENT,
                1f,
            )
        })
        bar.addView(close)
        column.addView(bar)
        column.addView(
            webView,
            LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                0,
                1f,
            ),
        )
        setContentView(column)
        applyServiceBar()
    }

    /** Names the two buttons of the bar in the person's language. */
    fun setServiceBar(backLabel: String, closeLabel: String) {
        this.backLabel = backLabel
        this.closeLabel = closeLabel
        applyServiceBar()
    }

    private fun applyServiceBar() {
        back?.let {
            it.text = backLabel
            it.contentDescription = backLabel
        }
        close?.let {
            it.text = closeLabel
            it.contentDescription = closeLabel
        }
    }

    private fun barButton(click: () -> Unit): Button =
        Button(this).apply {
            isAllCaps = false
            minimumWidth = dp(44)
            minimumHeight = 0
            setPadding(dp(12), 0, dp(12), 0)
            setBackgroundColor(Color.TRANSPARENT)
            setTextColor(Color.rgb(0xe8, 0xea, 0xee))
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.MATCH_PARENT,
            )
            setOnClickListener { click() }
        }

    private fun findWebView(view: View): WebView? {
        if (view is WebView) return view
        if (view is ViewGroup) {
            for (index in 0 until view.childCount) {
                findWebView(view.getChildAt(index))?.let { return it }
            }
        }
        return null
    }

    private fun dp(value: Int): Int = (value * resources.displayMetrics.density).toInt()
}
