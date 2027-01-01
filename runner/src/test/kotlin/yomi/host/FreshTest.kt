package yomi.host

import com.sun.net.httpserver.HttpServer
import eu.kanade.tachiyomi.network.GET
import eu.kanade.tachiyomi.network.NetworkHelper
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import java.net.InetSocketAddress
import java.nio.file.Files

class FreshTest {
    @Test
    fun aSiteIsAskedAgainOnceItsAnswersAreForgotten() {
        var asked = 0
        val site = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0).apply {
            createContext("/") { call ->
                val body = "${++asked}"
                call.responseHeaders.add("Cache-Control", "max-age=600")
                call.sendResponseHeaders(200, body.length.toLong())
                call.responseBody.use { it.write(body.toByteArray()) }
            }
            start()
        }
        try {
            android.content.Context.setDataDir(Files.createTempDirectory("fresh").toFile())
            val network = NetworkHelper(android.app.Application())
            // Extensions build their own client from this one.
            val client = network.client.newBuilder().build()
            val ask = { client.newCall(GET("http://127.0.0.1:${site.address.port}/")).execute().use { it.body.string() } }
            assertEquals("1", ask())
            assertEquals("1", ask())
            network.forgetAnswers()
            assertEquals("2", ask())
        } finally {
            site.stop(0)
        }
    }
}
