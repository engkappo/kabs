package io.github.engkappo.kabs

import android.Manifest
import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.provider.OpenableColumns
import android.provider.Settings
import android.text.InputType
import android.text.TextUtils
import android.text.format.Formatter
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.WindowInsets
import android.view.WindowManager
import android.widget.ArrayAdapter
import android.widget.BaseAdapter
import android.widget.Button
import android.widget.CheckBox
import android.widget.EditText
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import android.widget.ListView
import android.widget.ProgressBar
import android.widget.ScrollView
import android.widget.Spinner
import android.widget.TextView
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import kotlin.concurrent.thread

private val ARCHIVE_ENDINGS = listOf(
    ".kabs", ".kabs.001", ".zip", ".7z", ".rar", ".tar", ".gz", ".tgz", ".xz", ".txz",
    ".zst", ".bz2",
)

private fun isArchive(name: String) = ARCHIVE_ENDINGS.any { name.lowercase().endsWith(it) }

private fun stem(name: String): String {
    var result = name
    for (ending in listOf(".001", ".kabs", ".zip", ".7z", ".rar", ".gz", ".tgz", ".xz",
        ".txz", ".zst", ".bz2", ".tar")) {
        if (result.length > ending.length && result.lowercase().endsWith(ending)) {
            result = result.dropLast(ending.length)
        }
    }
    return result
}

/** One line of the list: a file on disk, or an entry inside an archive. */
private data class Row(val name: String, val path: String, val isDir: Boolean, val size: Long)

private class OpenArchive(
    val file: File,
    val password: String,
    val listing: JSONObject,
    var folder: String = "",
)

class MainActivity : Activity() {
    private lateinit var title: TextView
    private lateinit var subtitle: TextView
    private lateinit var list: ListView
    private lateinit var buttons: LinearLayout
    private val adapter = Rows()
    private val selected = LinkedHashSet<String>()
    private var rows = listOf<Row>()
    private var folder: File = Environment.getExternalStorageDirectory()
    private var archive: OpenArchive? = null
    /** Set while the user is picking files to add to this archive. */
    private var adding: OpenArchive? = null
    private var pending: Intent? = null
    private val main = Handler(Looper.getMainLooper())

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        buildLayout()
        pending = intent
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        pending = intent
    }

    override fun onResume() {
        super.onResume()
        if (!hasAccess()) {
            showAccessRequest()
            return
        }
        val waiting = pending
        pending = null
        if (waiting?.action == Intent.ACTION_VIEW && waiting.data != null) {
            openShared(waiting.data!!)
        } else {
            show()
        }
    }

    @Deprecated("Deprecated in Java")
    override fun onBackPressed() {
        if (!goUp()) {
            @Suppress("DEPRECATION")
            super.onBackPressed()
        }
    }

    // ---- layout -----------------------------------------------------------

    private fun dp(value: Int) = (value * resources.displayMetrics.density).toInt()

    private fun buildLayout() {
        title = TextView(this).apply {
            textSize = 19f
            setPadding(dp(16), dp(12), dp(16), 0)
            ellipsize = TextUtils.TruncateAt.START
            isSingleLine = true
        }
        subtitle = TextView(this).apply {
            alpha = 0.7f
            setPadding(dp(16), dp(2), dp(16), dp(8))
        }
        list = ListView(this).apply { adapter = this@MainActivity.adapter }
        buttons = LinearLayout(this).apply { setPadding(dp(8), dp(4), dp(8), dp(4)) }
        val bar = HorizontalScrollView(this).apply { addView(buttons) }
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            addView(title)
            addView(subtitle)
            addView(list, LinearLayout.LayoutParams(-1, 0, 1f))
            addView(bar)
        }
        if (Build.VERSION.SDK_INT >= 30) {
            root.setOnApplyWindowInsetsListener { view, insets ->
                val bars = insets.getInsets(
                    WindowInsets.Type.systemBars() or WindowInsets.Type.ime()
                )
                view.setPadding(bars.left, bars.top, bars.right, bars.bottom)
                insets
            }
        } else {
            root.fitsSystemWindows = true
        }
        setContentView(root)
    }

    private fun button(label: String, enabled: Boolean = true, action: () -> Unit) {
        buttons.addView(Button(this).apply {
            text = label
            isAllCaps = false
            isEnabled = enabled
            setOnClickListener { action() }
        })
    }

    private inner class Rows : BaseAdapter() {
        override fun getCount() = rows.size
        override fun getItem(position: Int) = rows[position]
        override fun getItemId(position: Int) = position.toLong()

        override fun getView(position: Int, convertView: View?, parent: ViewGroup): View {
            val view = (convertView as? LinearLayout) ?: LinearLayout(this@MainActivity).apply {
                gravity = Gravity.CENTER_VERTICAL
                setPadding(dp(8), dp(6), dp(16), dp(6))
                addView(CheckBox(context).apply { isFocusable = false })
                addView(TextView(context).apply {
                    textSize = 16f
                    setPadding(dp(8), dp(8), dp(8), dp(8))
                    textDirection = View.TEXT_DIRECTION_FIRST_STRONG
                }, LinearLayout.LayoutParams(0, -2, 1f))
                addView(TextView(context).apply { alpha = 0.6f })
            }
            val row = rows[position]
            val box = view.getChildAt(0) as CheckBox
            box.setOnCheckedChangeListener(null)
            box.isChecked = row.path in selected
            box.setOnCheckedChangeListener { _, ticked ->
                if (ticked) selected.add(row.path) else selected.remove(row.path)
                showButtons()
            }
            (view.getChildAt(1) as TextView).text = if (row.isDir) "📁 ${row.name}" else row.name
            (view.getChildAt(2) as TextView).text =
                if (row.isDir && archive == null) "" else size(row.size)
            view.setOnClickListener { open(row) }
            return view
        }
    }

    private fun size(bytes: Long) = Formatter.formatShortFileSize(this, bytes)

    // ---- navigation -------------------------------------------------------

    private fun show() {
        val open = archive
        rows = if (open == null) diskRows() else archiveRows(open)
        if (open == null) {
            title.text = folder.absolutePath
            subtitle.text = adding?.let { getString(R.string.add_to, it.file.name) } ?: ""
        } else {
            title.text = open.file.name +
                if (open.folder.isEmpty()) "" else " / ${open.folder}"
            val listing = open.listing
            var info = getString(
                R.string.archive_info,
                listing.getJSONArray("entries").length(),
                size(listing.getLong("total_size")),
                size(listing.getLong("stored_size")),
            )
            if (listing.getBoolean("encrypted")) info += " · " + getString(R.string.encrypted)
            subtitle.text = info
        }
        adapter.notifyDataSetChanged()
        showButtons()
    }

    private fun showButtons() {
        buttons.removeAllViews()
        val open = archive
        val target = adding
        if (target != null) {
            button(getString(R.string.add_n, selected.size), selected.isNotEmpty()) {
                update(target, add = selected.toList())
            }
            button(getString(R.string.up), folder.parentFile?.canRead() == true) { goUp() }
            button(getString(R.string.cancel)) { finishAdding(target) }
        } else if (open == null) {
            button(getString(R.string.up), folder.parentFile?.canRead() == true) { goUp() }
            button(getString(R.string.compress_n, selected.size), selected.isNotEmpty()) {
                askNewArchive()
            }
            button(getString(R.string.select_all), rows.isNotEmpty()) {
                if (selected.size == rows.size) selected.clear()
                else selected.addAll(rows.map { it.path })
                show()
            }
        } else {
            val label = if (selected.isEmpty()) getString(R.string.extract_all)
            else getString(R.string.extract_n, selected.size)
            button(label) { askDestination(open) }
            if (editable(open)) {
                button(getString(R.string.add_files)) { startAdding(open) }
                button(getString(R.string.delete_n, selected.size), selected.isNotEmpty()) {
                    confirmDelete(open)
                }
            }
            button(getString(R.string.test)) {
                startJob(job("test", open)) {}
            }
            if (open.listing.getString("format") == "kabs") {
                button(getString(R.string.protect)) {
                    startJob(
                        JSONObject().put("job", "protect")
                            .put("archive", open.file.path).put("percent", 5)
                    ) {}
                }
                button(getString(R.string.repair)) { repair(open.file) }
            }
            button(getString(R.string.close)) { closeArchive() }
        }
    }

    private fun diskRows(): List<Row> =
        (folder.listFiles() ?: emptyArray())
            .filter { !it.name.startsWith(".") && it.path != adding?.file?.path }
            .sortedWith(compareBy({ !it.isDirectory }, { it.name.lowercase() }))
            .map { Row(it.name, it.path, it.isDirectory, if (it.isDirectory) 0 else it.length()) }

    /** The direct children of the folder being shown inside the archive. */
    private fun archiveRows(open: OpenArchive): List<Row> {
        val prefix = if (open.folder.isEmpty()) "" else open.folder + "/"
        val found = LinkedHashMap<String, Row>()
        val entries = open.listing.getJSONArray("entries")
        for (i in 0 until entries.length()) {
            val entry = entries.getJSONObject(i)
            val path = entry.getString("path")
            if (!path.startsWith(prefix) || path.length == prefix.length) continue
            val rest = path.substring(prefix.length)
            val name = rest.substringBefore('/')
            val isDir = '/' in rest || entry.getBoolean("is_dir")
            val old = found[name]
            found[name] = Row(
                name, prefix + name, isDir || old?.isDir == true,
                (old?.size ?: 0) + entry.getLong("size"),
            )
        }
        return found.values.sortedWith(compareBy({ !it.isDir }, { it.name.lowercase() }))
    }

    private fun open(row: Row) {
        val open = archive
        when {
            open != null && row.isDir -> {
                open.folder = row.path
                selected.clear()
                show()
            }
            open == null && row.isDir -> {
                folder = File(row.path)
                selected.clear()
                show()
            }
            open == null && adding == null && isArchive(row.name) ->
                openArchive(File(row.path), "")
            else -> {
                if (!selected.remove(row.path)) selected.add(row.path)
                show()
            }
        }
    }

    private fun goUp(): Boolean {
        val open = archive
        selected.clear()
        if (open != null) {
            if (open.folder.isEmpty()) {
                closeArchive()
            } else {
                open.folder = open.folder.substringBeforeLast('/', "")
                show()
            }
            return true
        }
        val parent = folder.parentFile
        if (folder == Environment.getExternalStorageDirectory() || parent?.canRead() != true) {
            val target = adding ?: return false
            finishAdding(target)
            return true
        }
        folder = parent
        show()
        return true
    }

    private fun closeArchive() {
        archive = null
        selected.clear()
        show()
    }

    // ---- editing ----------------------------------------------------------

    /** Only our own formats and zip can change, and not a throwaway copy. */
    private fun editable(open: OpenArchive) =
        open.listing.getString("format") in listOf("kabs", "zip") &&
            !open.file.path.startsWith(cacheDir.path)

    private fun startAdding(open: OpenArchive) {
        adding = open
        archive = null
        selected.clear()
        folder = open.file.parentFile ?: Environment.getExternalStorageDirectory()
        show()
    }

    private fun finishAdding(open: OpenArchive) {
        adding = null
        archive = open
        selected.clear()
        show()
    }

    private fun confirmDelete(open: OpenArchive) {
        AlertDialog.Builder(this)
            .setMessage(getString(R.string.confirm_delete, selected.size))
            .setPositiveButton(R.string.ok) { _, _ ->
                update(open, remove = selected.toList())
            }
            .setNegativeButton(R.string.cancel, null)
            .show()
    }

    private fun update(
        open: OpenArchive,
        add: List<String> = emptyList(),
        remove: List<String> = emptyList(),
    ) {
        val request = job("update", open)
            .put("add", JSONArray(add))
            .put("into", open.folder)
            .put("remove", JSONArray(remove))
        startJob(request) {
            adding = null
            selected.clear()
            // Read it again to show what is in it now.
            openArchive(open.file, open.password, open.folder)
        }
    }

    // ---- opening ----------------------------------------------------------

    private fun openArchive(file: File, password: String, inside: String = "") {
        val waiting = AlertDialog.Builder(this)
            .setTitle(R.string.working)
            .setView(ProgressBar(this))
            .setCancelable(false)
            .show()
        thread {
            val reply = JSONObject(Native.list(file.path, password))
            main.post {
                if (isDestroyed) return@post
                waiting.dismiss()
                val code = reply.optString("code")
                when {
                    reply.getBoolean("ok") -> {
                        selected.clear()
                        adding = null
                        val opened =
                            OpenArchive(file, password, reply.getJSONObject("listing"), inside)
                        // The folder we were in may be gone now.
                        while (opened.folder.isNotEmpty() && archiveRows(opened).isEmpty()) {
                            opened.folder = opened.folder.substringBeforeLast('/', "")
                        }
                        archive = opened
                        show()
                    }
                    code == "password_required" || code == "wrong_password" ->
                        askPassword(code == "wrong_password") { openArchive(file, it, inside) }
                    code == "corrupt" && file.name.contains(".kabs") -> {
                        AlertDialog.Builder(this)
                            .setTitle(R.string.failed)
                            .setMessage(reply.getString("error"))
                            .setPositiveButton(R.string.repair) { _, _ -> repair(file) }
                            .setNegativeButton(R.string.cancel, null)
                            .show()
                    }
                    else -> message(getString(R.string.failed), reply.getString("error"))
                }
            }
        }
    }

    /** A file handed over by another app: copy it here first if need be. */
    private fun openShared(uri: Uri) {
        if (uri.scheme == "file") {
            openArchive(File(uri.path ?: return), "")
            return
        }
        thread {
            val result = runCatching {
                var name = "shared-archive"
                contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
                    ?.use { if (it.moveToFirst()) name = it.getString(0) ?: name }
                // The name comes from another app, so keep only its last part.
                name = File(name).name.ifEmpty { "shared-archive" }
                val dir = File(cacheDir, "shared").apply {
                    deleteRecursively()
                    mkdirs()
                }
                val copy = File(dir, name)
                contentResolver.openInputStream(uri)!!.use { input ->
                    copy.outputStream().use { input.copyTo(it) }
                }
                copy
            }
            main.post {
                result.fold(
                    { openArchive(it, "") },
                    { message(getString(R.string.failed), it.message ?: it.toString()) },
                )
            }
        }
    }

    // ---- jobs -------------------------------------------------------------

    private fun job(kind: String, open: OpenArchive) = JSONObject()
        .put("job", kind)
        .put("archive", open.file.path)
        .put("password", open.password.ifEmpty { JSONObject.NULL })

    private fun downloads() =
        Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)

    /** Where output goes for an archive: beside it, unless it is our own copy. */
    private fun homeOf(file: File): File =
        if (file.path.startsWith(cacheDir.path)) downloads() else file.parentFile ?: downloads()

    private fun askDestination(open: OpenArchive) {
        val field = EditText(this).apply {
            setText(File(homeOf(open.file), stem(open.file.name)).path)
        }
        AlertDialog.Builder(this)
            .setTitle(R.string.extract_to)
            .setView(padded(field))
            .setPositiveButton(R.string.ok) { _, _ ->
                val request = job("extract", open)
                    .put("dest", field.text.toString().trim())
                    .put("selection", JSONArray(selected.toList()))
                    .put("overwrite", "rename")
                startJob(request) {
                    selected.clear()
                    show()
                }
            }
            .setNegativeButton(R.string.cancel, null)
            .show()
    }

    private fun repair(file: File) {
        val output = File(homeOf(file), "repaired-${stem(file.name)}.kabs")
        startJob(
            JSONObject().put("job", "repair")
                .put("archive", file.path).put("output", output.path)
        ) { openArchive(output, "") }
    }

    private fun padded(view: View) = LinearLayout(this).apply {
        orientation = LinearLayout.VERTICAL
        setPadding(dp(20), dp(8), dp(20), 0)
        addView(view, LinearLayout.LayoutParams(-1, -2))
    }

    private fun askNewArchive() {
        val inputs = selected.toList()
        val first = File(inputs.first())
        val suggested = when {
            inputs.size > 1 -> folder.name
            first.isDirectory -> first.name
            else -> first.nameWithoutExtension
        }
        val form = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(8), dp(20), dp(8))
        }
        fun label(id: Int) = form.addView(TextView(this).apply { setText(id) })
        fun spinner(items: List<String>, start: Int) = Spinner(this).also {
            it.adapter = ArrayAdapter(this, android.R.layout.simple_spinner_dropdown_item, items)
            it.setSelection(start)
            form.addView(it)
        }

        label(R.string.name)
        val name = EditText(this).apply { setText(suggested) }
        form.addView(name)
        label(R.string.format)
        val formats = listOf("kabs", "zip", "7z", "tar.gz", "tar.xz", "tar.zst")
        val format = spinner(formats, 0)
        label(R.string.level)
        val level = spinner(resources.getStringArray(R.array.levels).toList(), 3)
        label(R.string.password_optional)
        val password = EditText(this).apply {
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
        }
        form.addView(password)
        label(R.string.recovery)
        val percents = listOf(0, 3, 5, 10, 20)
        val recovery = spinner(
            percents.map { if (it == 0) getString(R.string.none) else "$it%" }, 0
        )
        label(R.string.split)
        val volumes = listOf(0L, 25L, 100L, 700L, 4000L)
        val split = spinner(
            volumes.map { if (it == 0L) getString(R.string.none) else "$it MB" }, 0
        )

        AlertDialog.Builder(this)
            .setTitle(R.string.new_archive)
            .setView(ScrollView(this).apply { addView(form) })
            .setPositiveButton(R.string.ok) { _, _ ->
                val kind = formats[format.selectedItemPosition]
                val base = File(name.text.toString().trim()).name.ifEmpty { "archive" }
                // Never replace an archive that is already there.
                var output = File(folder, "$base.$kind")
                var n = 2
                while (output.exists() || File("${output.path}.001").exists()) {
                    output = File(folder, "$base ($n).$kind")
                    n++
                }
                val kabs = kind == "kabs"
                val secret = password.text.toString()
                val megabytes = volumes[split.selectedItemPosition]
                val options = JSONObject()
                    .put("format", kind)
                    .put("level", level.selectedItemPosition)
                    .put("password", secret.ifEmpty { JSONObject.NULL })
                    .put("recovery_percent", if (kabs) percents[recovery.selectedItemPosition] else 0)
                    .put(
                        "volume_size",
                        if (kabs && megabytes > 0) megabytes shl 20 else JSONObject.NULL,
                    )
                val request = JSONObject()
                    .put("job", "compress")
                    .put("inputs", JSONArray(inputs))
                    .put("output", output.path)
                    .put("options", options)
                startJob(request) {
                    selected.clear()
                    show()
                }
            }
            .setNegativeButton(R.string.cancel, null)
            .show()
    }

    /** Run a job off the main thread, showing progress until it ends. */
    private fun startJob(request: JSONObject, onSuccess: () -> Unit) {
        val bar = ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal).apply {
            max = 1000
        }
        val current = TextView(this).apply {
            isSingleLine = true
            ellipsize = TextUtils.TruncateAt.MIDDLE
        }
        val body = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(12), dp(20), 0)
            addView(bar, LinearLayout.LayoutParams(-1, -2))
            addView(current)
        }
        val dialog = AlertDialog.Builder(this)
            .setTitle(R.string.working)
            .setView(body)
            .setCancelable(false)
            .setNegativeButton(R.string.cancel, null)
            .show()
        // Set the listener afterwards so that the dialog stays until the job stops.
        dialog.getButton(AlertDialog.BUTTON_NEGATIVE).setOnClickListener { Native.cancel() }
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)

        var running = true
        val poll = object : Runnable {
            override fun run() {
                if (!running) return
                val state = JSONObject(Native.progress())
                bar.progress = (state.getDouble("fraction") * 1000).toInt()
                current.text = state.getString("current")
                main.postDelayed(this, 200)
            }
        }
        main.postDelayed(poll, 200)
        thread {
            val reply = JSONObject(Native.run(request.toString()))
            main.post {
                running = false
                if (isDestroyed) return@post
                dialog.dismiss()
                window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                if (reply.getBoolean("ok")) {
                    val report = reply.getJSONObject("report")
                    val warnings = report.getJSONArray("warnings")
                    var text = report.getString("message")
                    for (i in 0 until minOf(warnings.length(), 10)) {
                        text += "\n• " + warnings.getString(i)
                    }
                    onSuccess()
                    message(getString(R.string.done), text)
                } else if (reply.optString("code").let {
                        request.getString("job") == "update" &&
                            (it == "password_required" || it == "wrong_password")
                    }
                ) {
                    askPassword(reply.optString("code") == "wrong_password") {
                        startJob(request.put("password", it), onSuccess)
                    }
                } else if (reply.optString("code") != "cancelled") {
                    message(getString(R.string.failed), reply.getString("error"))
                }
            }
        }
    }

    // ---- dialogs and permission --------------------------------------------

    private fun message(heading: String, text: String) {
        AlertDialog.Builder(this)
            .setTitle(heading)
            .setMessage(text)
            .setPositiveButton(R.string.ok, null)
            .show()
    }

    private fun askPassword(wrong: Boolean, use: (String) -> Unit) {
        val field = EditText(this).apply {
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
        }
        val dialog = AlertDialog.Builder(this)
            .setTitle(R.string.password)
            .setView(padded(field))
            .setPositiveButton(R.string.ok) { _, _ -> use(field.text.toString()) }
            .setNegativeButton(R.string.cancel, null)
        if (wrong) dialog.setMessage(R.string.wrong_password)
        dialog.show()
    }

    private fun hasAccess() =
        if (Build.VERSION.SDK_INT >= 30) Environment.isExternalStorageManager()
        else checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE) ==
            PackageManager.PERMISSION_GRANTED

    private fun showAccessRequest() {
        rows = emptyList()
        adapter.notifyDataSetChanged()
        title.setText(R.string.app_name)
        subtitle.setText(R.string.access_needed)
        buttons.removeAllViews()
        button(getString(R.string.allow_access)) {
            if (Build.VERSION.SDK_INT >= 30) {
                startActivity(
                    Intent(
                        Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                        Uri.parse("package:$packageName"),
                    )
                )
            } else {
                requestPermissions(arrayOf(Manifest.permission.WRITE_EXTERNAL_STORAGE), 1)
            }
        }
    }
}
