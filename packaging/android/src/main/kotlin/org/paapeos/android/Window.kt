package org.paapeos.android

import android.view.View
import android.webkit.WebView
import androidx.activity.OnBackPressedCallback
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsCompat.Type

// What Android tells an activity alone, through objects that Rust cannot be:
// where its bars and its keyboard are, and that a person went back. build.gradle
// has the activity that Wry generates call these; the rest of the client is in
// crates/paapeos-android.

/** Whether the page at this address is one of the client's own (`OWN_PAGE` in crates/paapeos-desktop). */
private fun own(address: String?) = address == null || address == "about:blank"

/**
 * Keeps what `webView` shows clear of the system's bars and of the keyboard.
 *
 * From Android 15 an application is drawn under all of them, and the keyboard no
 * longer makes its window smaller: a field and its button stay behind it, unless
 * the web view is as recent as version 139. So the space is left here, the same
 * for every version, in the colour of the window (`page_ground`). Only the
 * client's own pages have a picture that goes on behind the upper bar: they are
 * told how tall it is, as the variable `--bar` of their style (gate.rs).
 */
internal fun WryActivity.fit(webView: WebView) {
    ViewCompat.setOnApplyWindowInsetsListener(findViewById(android.R.id.content)) { ground: View, insets ->
        val bars = insets.getInsets(Type.systemBars() or Type.displayCutout())
        val keyboard = insets.getInsets(Type.ime())
        val behind = own(webView.url)
        ground.setPadding(bars.left, if (behind) 0 else bars.top, bars.right, maxOf(bars.bottom, keyboard.bottom))
        if (behind) {
            val height = bars.top / resources.displayMetrics.density
            webView.evaluateJavascript("document.documentElement.style.setProperty('--bar','${height}px')", null)
        }
        WindowInsetsCompat.CONSUMED
    }

    onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
        /** To the page behind, past the client's own: each is over once another took its place. */
        override fun handleOnBackPressed() {
            val pages = webView.copyBackForwardList()
            val behind = (pages.currentIndex - 1 downTo 0).firstOrNull { !own(pages.getItemAtIndex(it).url) }
            if (behind != null) {
                webView.goBackOrForward(behind - pages.currentIndex)
            } else {
                // Nothing is: what Android does by itself.
                isEnabled = false
                onBackPressedDispatcher.onBackPressed()
                isEnabled = true
            }
        }
    })
}

/** Another page is in `webView`, which may be one of the client's own or not. */
internal fun refit(webView: WebView) {
    ViewCompat.requestApplyInsets(webView)
}
