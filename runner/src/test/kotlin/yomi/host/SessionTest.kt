package yomi.host

import com.sun.net.httpserver.HttpServer
import eu.kanade.tachiyomi.network.CloudflareChallengeException
import eu.kanade.tachiyomi.network.GET
import eu.kanade.tachiyomi.network.NetworkHelper
import okhttp3.Headers
import okhttp3.HttpUrl.Companion.toHttpUrl
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows
import java.net.InetSocketAddress
import java.nio.file.Files

class SessionTest {
    /** A site that only lets in who has its cookie and is the browser that got it. */
    private fun site(): HttpServer = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0).apply {
        createContext("/") { call ->
            val cookies = call.requestHeaders.getFirst("Cookie").orEmpty()
            val known = "cf_clearance=yes" in cookies && call.requestHeaders.getFirst("User-Agent") == "Window"
            if (!known) {
                call.responseHeaders.add("Server", "cloudflare")
                call.responseHeaders.add("cf-mitigated", "challenge")
            }
            val body = if (known) "pages" else "check"
            call.sendResponseHeaders(if (known) 200 else 403, body.length.toLong())
            call.responseBody.use { it.write(body.toByteArray()) }
        }
        start()
    }

    @Test
    fun aPassedCheckIsCarriedOn() {
        android.content.Context.setDataDir(Files.createTempDirectory("session").toFile())
        val app = android.app.Application()
        val network = NetworkHelper(app)
        val site = site()
        try {
            val url = "http://127.0.0.1:${site.address.port}/a"
            // Extensions name a browser of their own.
            val ask = { on: NetworkHelper ->
                on.client.newCall(GET(url, Headers.headersOf("User-Agent", "Extension"))).execute().use { it.body.string() }
            }
            assertEquals(url, assertThrows<CloudflareChallengeException> { ask(network) }.url)
            takeSession(network, url.toHttpUrl(), "Window", listOf("cf_clearance=yes; Path=/; Max-Age=600; HttpOnly", "; nonsense"))
            assertEquals("pages", ask(network))
            assertEquals("pages", ask(NetworkHelper(app)), "it is still there after a restart")

            network.cookieJar.clear()
            network.agents.clear()
            assertThrows<CloudflareChallengeException> { ask(network) }
            assertThrows<CloudflareChallengeException> { ask(NetworkHelper(app)) }
        } finally {
            site.stop(0)
        }
    }

    @Test
    fun aCheckCountsForTheSubdomainsOfItsCookie() {
        android.content.Context.setDataDir(Files.createTempDirectory("session").toFile())
        val network = NetworkHelper(android.app.Application())
        takeSession(network, "https://www.a.test/".toHttpUrl(), "Window", listOf("cf_clearance=1; Domain=.a.test"))
        assertEquals("Window", network.agents.of("img.a.test"))
        assertNull(network.agents.of("ba.test"))
        takeSession(network, "https://www.b.test/".toHttpUrl(), "Window", listOf("other=1; Domain=.b.test"))
        assertNull(network.agents.of("img.b.test"))
    }
}
