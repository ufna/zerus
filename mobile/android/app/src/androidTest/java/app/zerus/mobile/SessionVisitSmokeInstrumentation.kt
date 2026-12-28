package app.zerus.mobile

import android.app.Activity
import android.app.Instrumentation
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import org.json.JSONArray
import org.json.JSONObject

/** Fresh owned emulator only. The first VIEW precedes the asynchronous pairing read. */
class SessionVisitSmokeInstrumentation : Instrumentation() {
    private val session = "11111111-2222-4333-8444-555555555555"
    private val machine = "22222222-2222-4333-8444-555555555555"
    private val url = "zerus://open/v1.$session.427bef25a56bf7bcfc7a6fd051f512cb.42.acba25512100f80b"
    private val connection = Connection("fixture", "Example", "https://relay.example.test", "synthetic")
    private lateinit var model: ZerusViewModel

    override fun onCreate(arguments: Bundle?) { super.onCreate(arguments); start() }

    override fun callActivityOnCreate(activity: Activity, state: Bundle?) {
        super.callActivityOnCreate(activity, state)
        if (activity !is MainActivity) return
        model = activity.javaClass.getDeclaredMethod("getModel").apply { isAccessible = true }
            .invoke(activity) as ZerusViewModel
        val row = JSONObject().put("session_id", session).put("conversation_id", "conversation")
            .put("name", "codex/example/renamed").put("run_id", "resumed").put("agent", "codex")
            .put("tracked", true).put("state", "running").put("activity", "idle").put("phase", "idle")
        val computer = JSONObject().put("id", "computer").put("name", "Example").put("online", true)
            .put("machine_id", machine).put("snapshot", JSONObject().put("sessions", JSONArray().put(row)))
        val catalog = JSONObject().put("computers", JSONArray().put(computer)).toString()
        // Install before the main thread can resume the storage read. No request leaves this client.
        val client = OkHttpClient.Builder().addInterceptor { chain ->
            val request = chain.request()
            val listing = request.url.host == "relay.example.test" && request.url.encodedPath == "/v1/computers"
            val body = if (listing) catalog else "{}"
            Response.Builder().request(request).protocol(Protocol.HTTP_1_1).code(if (listing) 200 else 404)
                .message("Fixture").body(body.toResponseBody("application/json".toMediaType())).build()
        }.build()
        model.javaClass.getDeclaredField("api").apply { isAccessible = true }.set(model, RelayApi(client))
    }

    override fun onStart() {
        val result = Bundle()
        try {
            check(BuildConfig.DEBUG && Build.HARDWARE in setOf("ranchu", "goldfish"))
            val store = PrivateStore(targetContext)
            check(store.connections().isEmpty() && store.messageState() == MessageState() &&
                store.readState() == ConversationReadState()) { "Use a fresh disposable emulator" }
            store.saveConnections(listOf(connection))
            val intent = Intent(Intent.ACTION_VIEW, Uri.parse(url)).setPackage(targetContext.packageName)
                .addCategory(Intent.CATEGORY_BROWSABLE).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                .putExtra("session", "untrusted").putExtra("computer", "other")
            check(intent.resolveActivity(targetContext.packageManager)?.className == MainActivity::class.java.name)
            val activity = startActivitySync(intent)
            fun checkSelected() {
                val deadline = SystemClock.elapsedRealtime() + 20000
                var opened = false
                do {
                    runOnMainSync {
                        val target = model.selected?.target
                        opened = target?.sessionId == session && target.connectionId == connection.id &&
                            target.conversation == "conversation" && target.run == "resumed" &&
                            activity.intent.data == null && !activity.intent.hasExtra("session")
                    }
                    if (!opened) SystemClock.sleep(50)
                } while (!opened && SystemClock.elapsedRealtime() < deadline)
                check(opened) { "Link did not select the paired conversation" }
            }
            checkSelected()
            runOnMainSync {
                model.back()
                check(model.selected == null)
                model.showCatalog("accounts")
                callActivityOnNewIntent(activity, Intent(Intent.ACTION_VIEW, Uri.parse(url.substringBefore(".42.")))
                    .putExtra("session", "other"))
            }
            checkSelected()
            result.putString("stream", "Cold and warm VIEW selected the exact paired conversation and dropped extras.\n")
            finish(Activity.RESULT_OK, result)
        } catch (error: Throwable) {
            result.putString("stream", error.stackTraceToString())
            finish(Activity.RESULT_CANCELED, result)
        }
    }
}
