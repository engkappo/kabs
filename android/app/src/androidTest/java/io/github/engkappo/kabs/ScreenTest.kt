package io.github.engkappo.kabs

import android.content.Intent
import android.os.Environment
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.Until
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/** Taps through the real screens: compress, add, delete and extract. */
@RunWith(AndroidJUnit4::class)
class ScreenTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val device = UiDevice.getInstance(instrumentation)
    private val context = instrumentation.targetContext
    private val downloads =
        Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
    private val work = File(downloads, "kabs-ui")

    private fun shell(command: String) {
        device.executeShellCommand(command)
    }

    private fun waitFor(text: String) = checkNotNull(
        device.wait(Until.findObject(By.text(text)), 20_000)
    ) { "\"$text\" never appeared" }

    private fun tap(text: String) {
        waitFor(text).click()
        device.waitForIdle()
    }

    /** Dismiss the report of a finished job. */
    private fun done() {
        waitFor("Done")
        tap("OK")
    }

    private fun changeTheme(name: String) {
        checkNotNull(device.wait(Until.findObject(By.desc("Theme")), 20_000)).click()
        tap(name)
        device.waitForIdle()
    }

    private fun picture(name: String) {
        shell("screencap -p ${downloads.path}/kabs-screens/$name.png")
    }

    @Test
    fun compressAddDeleteExtract() {
        shell("appops set --uid ${context.packageName} MANAGE_EXTERNAL_STORAGE allow")
        shell("mkdir -p ${downloads.path}/kabs-screens")
        work.deleteRecursively()
        assertTrue("cannot create $work", work.mkdirs())
        for (name in listOf("a.txt", "b.txt", "extra.txt")) {
            File(work, name).writeText("contents of $name\n".repeat(50))
        }
        context.startActivity(
            Intent(context, MainActivity::class.java)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)
        )

        tap("Download")
        tap("kabs-ui")
        tap("a.txt")
        tap("b.txt")
        tap("Compress (2)")
        tap("OK")
        done()
        assertTrue(File(work, "kabs-ui.kabs").isFile)

        tap("kabs-ui.kabs")
        tap("Add files")
        tap("extra.txt")
        picture("picker")
        tap("Add (1)")
        done()
        waitFor("extra.txt")

        tap("a.txt")
        picture("archive-selected")
        changeTheme("Dark")
        // Still in the same archive, with the same file ticked.
        waitFor("Delete (1)")
        picture("archive-dark")
        changeTheme("Light")
        tap("Delete (1)")
        tap("OK")
        done()
        assertTrue(device.wait(Until.gone(By.text("a.txt")), 20_000))
        waitFor("b.txt")

        tap("Extract all")
        tap("OK")
        done()
        val out = File(work, "kabs-ui")
        assertEquals(listOf("b.txt", "extra.txt"), out.list()?.sorted())
        assertEquals(File(work, "extra.txt").readText(), File(out, "extra.txt").readText())
        work.deleteRecursively()
    }
}
