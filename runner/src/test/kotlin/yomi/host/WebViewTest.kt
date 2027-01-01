package yomi.host

import android.webkit.CookieManager
import android.webkit.JavascriptInterface
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import eu.kanade.tachiyomi.network.NetworkHelper
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.BeforeEach
import org.junit.jupiter.api.Test
import uy.kohesive.injekt.Injekt
import uy.kohesive.injekt.api.addSingleton
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.PrintStream
import java.nio.file.Files

/** The runner's web views, with the app's hidden browser played by this test. */
class WebViewTest {
    private val said = ByteArrayOutputStream()

    @BeforeEach
    fun setUp() {
        android.content.Context.setDataDir(Files.createTempDirectory("webview").toFile())
        Injekt.addSingleton(NetworkHelper(android.app.Application()))
        Protocol.out = PrintStream(said, true, "UTF-8")
    }

    /** The lines sent to the browser so far. */
    private fun lines(): List<JsonObject> =
        said.toString(Charsets.UTF_8).lines().filter { it.isNotBlank() }.map { Json.parseToJsonElement(it).jsonObject }

    /** Waits for a line that `matches`. */
    private fun line(matches: (JsonObject) -> Boolean): JsonObject {
        val end = System.currentTimeMillis() + 3000
        while (System.currentTimeMillis() < end) {
            lines().firstOrNull(matches)?.let { return it }
            Thread.sleep(20)
        }
        throw AssertionError("no such line in ${lines()}")
    }

    private fun event(fields: String) = WebViews.onEvent(Json.parseToJsonElement(fields).jsonObject)

    private fun JsonObject.s(key: String) = this[key]?.jsonPrimitive?.content

    @Test
    fun aWebViewCanBeMade() {
        val view = WebView(null)
        val create = line { it.s("wv") == "create" }
        assertEquals(JsonPrimitive(view.id), create["view"])
    }

    @Test
    fun requestsAreAnswered() {
        val view = WebView(null)
        var headers: Map<String, String> = emptyMap()
        view.setWebViewClient(object : WebViewClient() {
            override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse? {
                if (!request.url.toString().endsWith("/f")) return null
                headers = request.requestHeaders
                return WebResourceResponse("text/plain", "utf-8", ByteArrayInputStream("x".toByteArray()))
            }
        })
        val id = view.id
        event("""{"wvEvent":"request","view":$id,"id":"$id-1","url":"https://a.test/f","method":"GET","main":false,"headers":{"X-T":"1"}}""")
        val answer = line { it.s("wv") == "answer" && it.s("id") == "$id-1" }
        assertEquals(JsonPrimitive(id), answer["view"])
        val response = answer["response"]!!.jsonObject
        assertEquals("eA==", response.s("body"))
        assertEquals("200", response.s("status"))
        assertEquals("1", headers["X-T"])
        event("""{"wvEvent":"request","view":$id,"id":"$id-2","url":"https://a.test/g","method":"GET","main":false,"headers":{}}""")
        val other = line { it.s("wv") == "answer" && it.s("id") == "$id-2" }
        assertEquals(JsonNull, other["response"])
    }

    @Test
    fun responsesKeepTheirCharset() {
        val view = WebView(null)
        view.setWebViewClient(object : WebViewClient() {
            override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse? {
                val body = ByteArrayInputStream("漫画".toByteArray())
                return if (request.url.toString().endsWith("/own"))
                    WebResourceResponse("text/html", "utf-8", 200, "OK", mapOf("content-type" to "text/plain; charset=shift_jis"), body)
                else WebResourceResponse("text/html", "utf-8", body)
            }
        })
        val id = view.id
        event("""{"wvEvent":"request","view":$id,"id":"$id-5","url":"https://a.test/h","method":"GET","main":false,"headers":{}}""")
        val headers = line { it.s("id") == "$id-5" }["response"]!!.jsonObject["headers"]!!.jsonObject
        assertEquals("text/html; charset=utf-8", headers["Content-Type"]?.jsonPrimitive?.content)
        event("""{"wvEvent":"request","view":$id,"id":"$id-6","url":"https://a.test/own","method":"GET","main":false,"headers":{}}""")
        val own = line { it.s("id") == "$id-6" }["response"]!!.jsonObject["headers"]!!.jsonObject
        assertEquals(listOf("content-type"), own.keys.filter { it.equals("content-type", ignoreCase = true) })
        assertEquals("text/plain; charset=shift_jis", own["content-type"]?.jsonPrimitive?.content)
    }

    class Bridge {
        @JavascriptInterface fun twice(s: String) = s + s
        @JavascriptInterface fun nothing() {}
    }

    @Test
    fun interfaceCallsReturnTheirValue() {
        val view = WebView(null)
        view.addJavascriptInterface(Bridge(), "bridge")
        val id = view.id
        event("""{"wvEvent":"call","view":$id,"id":"$id-2","name":"bridge","method":"twice","args":["漫画"]}""")
        assertEquals(JsonPrimitive("漫画漫画"), line { it.s("id") == "$id-2" }["value"])
        event("""{"wvEvent":"call","view":$id,"id":"$id-3","name":"bridge","method":"nothing","args":[]}""")
        assertEquals(JsonNull, line { it.s("id") == "$id-3" }["value"])
        // Nobody may call what is not marked for JavaScript, and the page still gets an answer.
        event("""{"wvEvent":"call","view":$id,"id":"$id-4","name":"bridge","method":"toString","args":[]}""")
        assertEquals(JsonNull, line { it.s("id") == "$id-4" }["value"])
    }

    @Test
    fun cookiesFromThePageReachTheJar() {
        val view = WebView(null)
        event("""{"wvEvent":"cookies","view":${view.id},"url":"https://a.test/","cookies":["k=v; Path=/"]}""")
        assertEquals("k=v", CookieManager.getInstance().getCookie("https://a.test/"))
    }

    @Test
    fun loadCarriesTheJarsCookies() {
        // A site of its own, as the jar outlives each test.
        CookieManager.getInstance().setCookie("https://load.test/", "a=1")
        val view = WebView(null)
        view.loadUrl("https://load.test/x")
        val load = line { it.s("wv") == "load" }
        assertEquals("a=1", load.s("cookies"))
        assertTrue(load["headers"] is JsonElement)
    }
}
