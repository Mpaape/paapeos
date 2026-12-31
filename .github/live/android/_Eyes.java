import android.accessibilityservice.AccessibilityServiceInfo;
import android.app.UiAutomation;
import android.graphics.Rect;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityWindowInfo;
import java.io.BufferedReader;
import java.io.InputStreamReader;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * Reads the telephone's screen for _phone.py, as often as it is asked: for each
 * line it is given, a line of JSON with the package in front and every text,
 * field and button that is in sight.
 *
 * It is what `uiautomator dump` does, with the connection that command makes
 * (/system/framework/uiautomator.jar), but it stays connected: the command takes
 * two to four seconds each time, and on Android 16 finds no window at all once
 * the keyboard closed under a finger.
 */
final class Eyes {
    public static void main(String[] arguments) throws Exception {
        Class<?> wrapper = Class.forName("com.android.uiautomator.core.UiAutomationShellWrapper");
        Object connection = wrapper.getConstructor().newInstance();
        wrapper.getMethod("connect").invoke(connection);
        UiAutomation automation = (UiAutomation) wrapper.getMethod("getUiAutomation").invoke(connection);
        AccessibilityServiceInfo service = automation.getServiceInfo();
        service.flags |= AccessibilityServiceInfo.FLAG_RETRIEVE_INTERACTIVE_WINDOWS
                | AccessibilityServiceInfo.FLAG_REPORT_VIEW_IDS
                | AccessibilityServiceInfo.FLAG_INCLUDE_NOT_IMPORTANT_VIEWS;
        automation.setServiceInfo(service);

        BufferedReader asked = new BufferedReader(new InputStreamReader(System.in));
        while (asked.readLine() != null) {
            String said;
            try {
                // A node read a moment ago may have changed since.
                automation.clearCache();
                said = screen(automation).toString();
            } catch (RuntimeException gone) {
                // A window that closed while it was read: the next look is another.
                said = "{\"front\":\"\",\"nodes\":[]}";
            }
            System.out.println(said);
        }
    }

    private static JSONObject screen(UiAutomation automation) throws JSONException {
        JSONArray nodes = new JSONArray();
        String front = "";
        for (AccessibilityWindowInfo window : automation.getWindows()) {
            // Not the bars nor the keyboard.
            if (window.getType() != AccessibilityWindowInfo.TYPE_APPLICATION) {
                continue;
            }
            AccessibilityNodeInfo root = window.getRoot();
            if (root == null) {
                continue;
            }
            if (window.isFocused() || front.isEmpty()) {
                front = String.valueOf(root.getPackageName());
            }
            Rect bounds = new Rect();
            window.getBoundsInScreen(bounds);
            tell(root, bounds, nodes);
        }
        return new JSONObject().put("front", front).put("nodes", nodes);
    }

    private static void tell(AccessibilityNodeInfo node, Rect within, JSONArray nodes) throws JSONException {
        Rect box = new Rect();
        node.getBoundsInScreen(box);
        if (!box.intersect(within)) {
            box.setEmpty();
        }
        String pkg = text(node.getPackageName());
        String kind = text(node.getClassName());
        nodes.put(new JSONObject()
                .put("text", text(node.getText()))
                .put("name", text(node.getContentDescription()))
                .put("kind", kind)
                .put("id", text(node.getViewIdResourceName()))
                .put("package", pkg)
                .put("password", node.isPassword())
                .put("box", new JSONArray().put(box.left).put(box.top).put(box.right).put(box.bottom)));
        // The client's pages are asked themselves (_page.js); its native
        // views around a web view, such as a service's bar, are walked.
        if ("org.paapeos.android".contentEquals(pkg) && "android.webkit.WebView".equals(kind)) {
            return;
        }
        for (int n = 0; n < node.getChildCount(); n++) {
            AccessibilityNodeInfo child = node.getChild(n);
            if (child != null && child.isVisibleToUser()) {
                tell(child, within, nodes);
            }
        }
    }

    private static String text(CharSequence said) {
        return said == null ? "" : said.toString();
    }
}
