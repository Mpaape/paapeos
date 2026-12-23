package org.paapeos.tv;

import android.app.Activity;
import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.net.Uri;
import android.os.Bundle;
import android.view.KeyEvent;
import android.webkit.JavascriptInterface;
import android.webkit.WebSettings;
import android.webkit.WebView;

import org.json.JSONObject;

import java.io.UnsupportedEncodingException;
import java.net.URLEncoder;
import java.util.ArrayList;

/**
 * The Android TV host: one WebView over the television module's page
 * (Rust to WebAssembly, in the application's assets), and the bridge the
 * page reaches this system through: leaving, opening another application
 * or address, and the player activity. Every rule of the household is the
 * module's; this class holds no rule of its own.
 */
public final class MainActivity extends Activity {
    private static final int PLAYER = 4242;
    /** The packages a video link is handed to (ADR 54), and the next name
     *  its source gives it. Which addresses are video links is what their
     *  own manifests say. */
    private static final String[] VIDEO_APPS = {"org.schabi.newpipe", "net.newpipe.app"};

    private WebView webView;

    /**
     * What opens an application: its television entry, which may be its only
     * one, or else the one it has for every device.
     */
    private Intent launchIntent(String packageName) {
        Intent television = getPackageManager().getLeanbackLaunchIntentForPackage(packageName);
        return television != null
                ? television
                : getPackageManager().getLaunchIntentForPackage(packageName);
    }

    /** Opens what an intent names, when something on this television does. */
    private boolean view(final Intent intent) {
        if (intent.resolveActivity(getPackageManager()) == null) {
            return false;
        }
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                try {
                    startActivity(intent);
                } catch (RuntimeException ignored) {
                    // It went away between the two: nothing opens.
                }
            }
        });
        return true;
    }

    /** What the page calls, by the name `paapeosAndroid`. */
    public final class Bridge {
        /** What this television is, for the name it asks approval under. */
        @JavascriptInterface
        public String model() {
            return android.os.Build.MODEL;
        }

        @JavascriptInterface
        public void exitApp() {
            runOnUiThread(new Runnable() {
                @Override
                public void run() {
                    finish();
                }
            });
        }

        @JavascriptInterface
        public boolean openUrl(final String url) {
            if (url == null || url.isEmpty()) {
                return false;
            }
            return view(new Intent(Intent.ACTION_VIEW, Uri.parse(url)));
        }

        /** Hands a video link to the first video application that takes it;
         *  false when none does. */
        @JavascriptInterface
        public boolean openVideo(String url) {
            if (url == null || url.isEmpty()) {
                return false;
            }
            for (String app : VIDEO_APPS) {
                Intent intent = new Intent(Intent.ACTION_VIEW, Uri.parse(url));
                if (view(intent.setPackage(app))) {
                    return true;
                }
            }
            return false;
        }

        @JavascriptInterface
        public boolean isInstalled(String packageName) {
            return packageName != null && launchIntent(packageName) != null;
        }

        @JavascriptInterface
        public boolean launchApp(final String packageName) {
            if (packageName == null || packageName.isEmpty()) {
                return false;
            }
            final Intent intent = launchIntent(packageName);
            if (intent == null) {
                return false;
            }
            runOnUiThread(new Runnable() {
                @Override
                public void run() {
                    startActivity(intent);
                }
            });
            return true;
        }

        @JavascriptInterface
        public boolean play(final String url) {
            if (url == null || url.isEmpty()) {
                return false;
            }
            runOnUiThread(new Runnable() {
                @Override
                public void run() {
                    Intent intent = new Intent(MainActivity.this, PlayerActivity.class);
                    intent.putExtra(PlayerActivity.EXTRA_URL, url);
                    startActivityForResult(intent, PLAYER);
                }
            });
            return true;
        }
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        webView = new WebView(this);
        WebSettings settings = webView.getSettings();
        settings.setJavaScriptEnabled(true);
        settings.setDomStorageEnabled(true);
        settings.setMediaPlaybackRequiresUserGesture(false);
        // The page is a file of this application and the server is a remote
        // origin: without this the WebView refuses the server's answers
        // before any rule of ours runs. The application opens only the
        // server it was packed with.
        settings.setAllowUniversalAccessFromFileURLs(true);
        settings.setAllowFileAccess(true);
        webView.addJavascriptInterface(new Bridge(), "paapeosAndroid");
        setContentView(webView);
        webView.loadUrl("file:///android_asset/index.html" + query());
    }

    /** The settings of the manifest, as the page's own address: the same
     *  names the module reads from its page, so a value in the package and
     *  a value in the address mean the same thing. */
    private String query() {
        String[] names = {"server", "probe-media", "probe-app", "stream-app", "lang", "name"};
        ArrayList<String> parts = new ArrayList<String>();
        for (String name : names) {
            // A manifest's names are written with '_'.
            String value = meta("paapeos." + name.replace('-', '_'));
            if (value != null && !value.isEmpty()) {
                try {
                    parts.add(name + "=" + URLEncoder.encode(value, "UTF-8"));
                } catch (UnsupportedEncodingException ignored) {
                    // UTF-8 is always there.
                }
            }
        }
        return parts.isEmpty() ? "" : "?" + String.join("&", parts);
    }

    private String meta(String name) {
        try {
            ActivityInfo info = getPackageManager().getActivityInfo(
                    getComponentName(), android.content.pm.PackageManager.GET_META_DATA);
            Bundle bundle = info.metaData;
            return bundle == null ? null : bundle.getString(name);
        } catch (android.content.pm.PackageManager.NameNotFoundException e) {
            return null;
        }
    }

    @Override
    public boolean onKeyDown(int keyCode, KeyEvent event) {
        if (keyCode == KeyEvent.KEYCODE_BACK && webView != null) {
            // The module reads key codes, and so the return of a Tizen
            // remote is the one it is given here; going back one place,
            // and leaving at the first one, are its rules (with this host
            // called to finish when it says to leave).
            webView.evaluateJavascript(
                    "document.dispatchEvent(new KeyboardEvent('keydown',"
                            + "{keyCode:10009, bubbles:true}))",
                    null);
            return true;
        }
        return super.onKeyDown(keyCode, event);
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode != PLAYER || webView == null) {
            return;
        }
        String details = data == null ? "" : data.getStringExtra(PlayerActivity.EXTRA_DETAILS);
        boolean ok = data != null && data.getBooleanExtra(PlayerActivity.EXTRA_OK, false);
        if (details == null) {
            details = "";
        }
        // The module waits for this one call, through the promise it made
        // when it asked the player to play.
        webView.evaluateJavascript(
                "window.paapeosAndroidPlayer && window.paapeosAndroidPlayer("
                        + JSONObject.quote(details) + ", " + ok + ")",
                null);
    }

    @Override
    protected void onDestroy() {
        if (webView != null) {
            webView.destroy();
        }
        super.onDestroy();
    }
}
