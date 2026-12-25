package io.github.engkappo.kabs

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/** Runs the real native library on a device through every format. */
@RunWith(AndroidJUnit4::class)
class NativeTest {
    private val root = File(InstrumentationRegistry.getInstrumentation().targetContext.cacheDir, "t")

    private fun run(job: JSONObject) {
        val reply = JSONObject(Native.run(job.toString()))
        assertTrue(reply.toString(), reply.getBoolean("ok"))
    }

    @Test
    fun everyFormatRoundTrips() {
        root.deleteRecursively()
        val input = File(root, "in").apply { mkdirs() }
        val text = "Kabs على أندرويد. ".repeat(20000)
        File(input, "ملف.txt").writeText(text)

        for (format in listOf("kabs", "zip", "7z", "tar.gz", "tar.xz", "tar.zst")) {
            val secret: Any = if (format in listOf("kabs", "zip", "7z")) "pw" else JSONObject.NULL
            val archive = File(root, "a.$format")
            run(
                JSONObject().put("job", "compress")
                    .put("inputs", JSONArray(listOf(input.path)))
                    .put("output", archive.path)
                    .put("options", JSONObject().put("format", format).put("level", 5)
                        .put("password", secret))
            )
            val listing = JSONObject(Native.list(archive.path, if (secret == "pw") "pw" else ""))
            assertTrue(listing.toString(), listing.getBoolean("ok"))
            val out = File(root, "out-$format")
            run(
                JSONObject().put("job", "extract").put("archive", archive.path)
                    .put("dest", out.path).put("password", secret)
            )
            assertEquals(format, text, File(out, "in/ملف.txt").readText())
            if (format == "kabs" || format == "zip") {
                val extra = File(root, "extra.txt").apply { writeText("more") }
                run(
                    JSONObject().put("job", "update").put("archive", archive.path)
                        .put("add", JSONArray(listOf(extra.path))).put("into", "in")
                        .put("remove", JSONArray(listOf("in/ملف.txt"))).put("password", secret)
                )
                val after = JSONObject(Native.list(archive.path, "pw")).toString()
                assertTrue(after, "extra.txt" in after && "ملف.txt" !in after)
            }
        }
    }
}
