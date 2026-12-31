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

/**
 * Whether the page at this address is one of the client's own. On the screen it is at
 * `about:blank` (`OWN_PAGE` in crates/paapeos-desktop); in the list of the pages behind,
 * it has the address of what it was made from, which is `data:`.
 */
private fun own(address: String?) = address == null || address == "about:blank" || address.startsWith("data:")

/**
 * Keeps what `webView` shows clear of the system's bars and of the keyboard.
 *
 * From Android 15 an application is drawn under all of them, and the keyboard no
 * longer makes its window smaller: a field and its button stay behind it, unless
 * the web view is as recent as version 139. So the space is left here, the same
 * for every version, in the colour of the window (`page_ground`). Only the
 * client's own pages have a picture that goes on behind the upper bar: they keep
 * the rest below it themselves (gate.rs). A service's screen always stays below
 * it, since the client's own bar stands above the service's page.
 */
internal fun WryActivity.fit(webView: WebView) {
    ViewCompat.setOnApplyWindowInsetsListener(findViewById(android.R.id.content)) { ground: View, insets ->
        val bars = insets.getInsets(Type.systemBars() or Type.displayCutout())
        val keyboard = insets.getInsets(Type.ime())
        val top = if (this !is ServiceActivity && own(webView.url)) 0 else bars.top
        ground.setPadding(bars.left, top, bars.right, maxOf(bars.bottom, keyboard.bottom))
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

/**
 * Another page is in `webView`, or a step of the same one. When it is the first
 * after one of the client's own, those behind only led there: they are forgotten
 * now, before the page adds a step of its own for Back to undo.
 */
internal fun refit(webView: WebView) {
    val pages = webView.copyBackForwardList()
    val at = pages.currentIndex
    if (at > 0 && !own(pages.getItemAtIndex(at).url) && own(pages.getItemAtIndex(at - 1).url)) {
        webView.clearHistory()
    }
    ViewCompat.requestApplyInsets(webView)
}
