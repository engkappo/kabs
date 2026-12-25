package io.github.engkappo.kabs

import android.Manifest
import android.app.Activity
import android.app.AlertDialog
import android.content.Context
import android.content.res.ColorStateList
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.Drawable
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.text.format.DateFormat
import java.util.Date
import android.widget.FrameLayout
import android.widget.ImageButton
import android.widget.ImageView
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
import android.widget.CheckBox
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ListView
import android.widget.ProgressBar
import android.widget.ScrollView
import android.widget.Spinner
import android.widget.TextView
import android.window.OnBackInvokedCallback
import android.window.OnBackInvokedDispatcher
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import kotlin.concurrent.thread

private const val PRIVACY_URL = "https://github.com/engkappo/kabs/blob/main/PRIVACY.md"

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
private data class Row(
    val name: String,
    val path: String,
    val isDir: Boolean,
    val size: Long,
    val modified: Long = 0,
)

/** What survives the activity being rebuilt, as when the theme changes. */
private class Kept(
    val folder: File,
    val archive: OpenArchive?,
    val adding: OpenArchive?,
    val selected: List<String>,
)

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
    private lateinit var back: ImageButton
    private lateinit var empty: TextView
    private lateinit var access: LinearLayout
    /** A job is running; the screen must not be rebuilt under it. */
    private var busy = false
    private var themeChanged = false
    private val adapter = Rows()
    private val selected = LinkedHashSet<String>()
    private var rows = listOf<Row>()
    private var folder: File = Environment.getExternalStorageDirectory()
    private var archive: OpenArchive? = null
    /** Set while the user is picking files to add to this archive. */
    private var adding: OpenArchive? = null
    private var pending: Intent? = null
    private val main = Handler(Looper.getMainLooper())

    override fun attachBaseContext(base: Context) {
        super.attachBaseContext(base)
        val night = when (Appearance.chosen(base)) {
            Appearance.DARK -> Configuration.UI_MODE_NIGHT_YES
            Appearance.LIGHT -> Configuration.UI_MODE_NIGHT_NO
            else -> return
        }
        applyOverrideConfiguration(Configuration().apply {
            uiMode = night
            // Zero keeps the user's own text size.
            fontScale = 0f
        })
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        buildLayout()
        val kept = lastNonConfigurationInstance as? Kept
        if (kept != null) {
            folder = kept.folder
            archive = kept.archive
            adding = kept.adding
            selected.addAll(kept.selected)
        } else if (savedInstanceState == null) {
            pending = intent
        }
    }

    @Deprecated("Deprecated in Java")
    override fun onRetainNonConfigurationInstance(): Any =
        Kept(folder, archive, adding, selected.toList())

    /** The system switched between light and dark. */
    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        if (Appearance.chosen(this) != Appearance.SYSTEM) return
        val night = newConfig.uiMode and Configuration.UI_MODE_NIGHT_MASK
        if (night == shownNight) return
        if (busy) themeChanged = true else recreate()
    }

    private var shownNight = 0
    private var backWatcher: OnBackInvokedCallback? = null

    /**
     * Android 13 and later ask beforehand who handles "back" instead of calling
     * onBackPressed. Claim it only while there is somewhere to go up to.
     */
    private fun watchBack(needed: Boolean) {
        if (Build.VERSION.SDK_INT < 33) return
        val watcher = backWatcher
        if (needed && watcher == null) {
            backWatcher = OnBackInvokedCallback { goUp() }.also {
                onBackInvokedDispatcher.registerOnBackInvokedCallback(
                    OnBackInvokedDispatcher.PRIORITY_DEFAULT, it,
                )
            }
        } else if (!needed && watcher != null) {
            onBackInvokedDispatcher.unregisterOnBackInvokedCallback(watcher)
            backWatcher = null
        }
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

    private fun colour(id: Int) = getColor(id)

    private fun rounded(fill: Int, radius: Int, line: Int = 0) = GradientDrawable().apply {
        cornerRadius = dp(radius).toFloat()
        setColor(fill)
        if (line != 0) setStroke(dp(1), line)
    }

    /** Makes a view show where it was touched, on top of its own background. */
    private fun touchable(view: View, background: Drawable?) {
        view.background = RippleDrawable(
            ColorStateList.valueOf(colour(R.color.accent) and 0x33FFFFFF),
            background,
            rounded(Color.WHITE, 14),
        )
    }

    private fun iconButton(icon: Int, label: Int, action: () -> Unit) = ImageButton(this).apply {
        setImageResource(icon)
        imageTintList = ColorStateList.valueOf(colour(R.color.text))
        contentDescription = getString(label)
        touchable(this, null)
        setOnClickListener { action() }
        layoutParams = LinearLayout.LayoutParams(dp(48), dp(48))
    }

    private fun label(size: Float, color: Int = R.color.text) = TextView(this).apply {
        textSize = size
        setTextColor(colour(color))
        textDirection = View.TEXT_DIRECTION_FIRST_STRONG
    }

    /** Lines start at the reading side, even a Latin name on an Arabic screen. */
    private fun TextView.atStart() = apply { textAlignment = View.TEXT_ALIGNMENT_VIEW_START }

    private fun buildLayout() {
        shownNight = resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK
        back = iconButton(R.drawable.ic_back, R.string.back) { goUp() }
        title = label(20f).apply {
            typeface = Typeface.DEFAULT_BOLD
            isSingleLine = true
            ellipsize = TextUtils.TruncateAt.MIDDLE
        }
        subtitle = label(13f, R.color.muted).apply {
            maxLines = 2
            ellipsize = TextUtils.TruncateAt.END
        }
        val titles = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(8), 0, dp(8), 0)
            addView(title.atStart())
            addView(subtitle.atStart())
        }
        val top = LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(8), dp(10), dp(8), dp(10))
            addView(back)
            addView(titles, LinearLayout.LayoutParams(0, -2, 1f))
            addView(iconButton(R.drawable.ic_theme, R.string.theme) { chooseTheme() })
        }

        list = ListView(this).apply {
            adapter = this@MainActivity.adapter
            divider = null
            clipToPadding = false
            setPadding(dp(8), dp(4), dp(8), dp(8))
        }
        empty = label(15f, R.color.muted).apply {
            setText(R.string.empty)
            gravity = Gravity.CENTER
        }
        access = accessPanel()
        val middle = FrameLayout(this).apply {
            addView(list)
            addView(empty)
            addView(access)
        }

        buttons = LinearLayout(this).apply {
            setPadding(dp(6), dp(8), dp(6), dp(8))
            setBackgroundColor(colour(R.color.surface))
        }

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(colour(R.color.bg))
            addView(top)
            addView(middle, LinearLayout.LayoutParams(-1, 0, 1f))
            addView(View(context).apply { setBackgroundColor(colour(R.color.border)) },
                LinearLayout.LayoutParams(-1, dp(1)))
            addView(buttons)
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

    /** One entry of the bottom bar: an icon over its name, all of equal width. */
    private fun button(
        icon: Int,
        text: String,
        enabled: Boolean = true,
        primary: Boolean = false,
        danger: Boolean = false,
        action: () -> Unit,
    ) {
        val tint = colour(
            when {
                primary -> R.color.on_accent
                danger -> R.color.danger
                else -> R.color.text
            }
        )
        val image = ImageView(this).apply {
            setImageResource(icon)
            imageTintList = ColorStateList.valueOf(tint)
        }
        val name = label(12f).apply {
            this.text = text
            setTextColor(tint)
            gravity = Gravity.CENTER
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
        }
        val item = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER
            setPadding(dp(2), dp(8), dp(2), dp(8))
            addView(image, LinearLayout.LayoutParams(dp(24), dp(24)))
            addView(name, LinearLayout.LayoutParams(-1, -2))
            isClickable = true
            isFocusable = true
            isEnabled = enabled
            alpha = if (enabled) 1f else 0.35f
            setOnClickListener { action() }
        }
        touchable(item, if (primary) rounded(colour(R.color.accent), 14) else null)
        buttons.addView(item, LinearLayout.LayoutParams(0, -2, 1f).apply {
            marginStart = dp(2)
            marginEnd = dp(2)
        })
    }

    private fun counted(text: Int, withCount: Int) =
        if (selected.isEmpty()) getString(text) else getString(withCount, selected.size)

    private fun iconFor(row: Row) = when {
        row.isDir -> R.drawable.ic_folder
        isArchive(row.name) -> R.drawable.ic_archive
        else -> R.drawable.ic_file
    }

    private fun detailOf(row: Row): String {
        if (row.isDir) return getString(R.string.folder)
        if (row.modified <= 0) return size(row.size)
        val date = DateFormat.getDateFormat(this).format(Date(row.modified))
        return "${size(row.size)}  ·  $date"
    }

    private class RowViews(
        val icon: ImageView,
        val name: TextView,
        val detail: TextView,
        val box: CheckBox,
    )

    private fun newRow(): LinearLayout {
        val views = RowViews(
            ImageView(this).apply {
                setPadding(dp(9), dp(9), dp(9), dp(9))
                background = rounded(colour(R.color.soft), 12)
                imageTintList = ColorStateList.valueOf(colour(R.color.accent))
            },
            label(16f).apply {
                maxLines = 2
                ellipsize = TextUtils.TruncateAt.END
            },
            label(12f, R.color.muted),
            CheckBox(this).apply { isFocusable = false },
        )
        val texts = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(14), 0, dp(8), 0)
            addView(views.name.atStart())
            addView(views.detail.atStart())
        }
        return LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            minimumHeight = dp(64)
            setPadding(dp(8), dp(6), dp(4), dp(6))
            addView(views.icon, LinearLayout.LayoutParams(dp(42), dp(42)))
            addView(texts, LinearLayout.LayoutParams(0, -2, 1f))
            addView(views.box)
            tag = views
        }
    }

    private inner class Rows : BaseAdapter() {
        override fun getCount() = rows.size
        override fun getItem(position: Int) = rows[position]
        override fun getItemId(position: Int) = position.toLong()

        override fun getView(position: Int, convertView: View?, parent: ViewGroup): View {
            val view = (convertView as? LinearLayout) ?: newRow()
            val views = view.tag as RowViews
            val row = rows[position]
            views.icon.setImageResource(iconFor(row))
            views.name.text = row.name
            views.detail.text = detailOf(row)
            views.box.setOnCheckedChangeListener(null)
            views.box.isChecked = row.path in selected
            views.box.setOnCheckedChangeListener { _, ticked ->
                if (ticked) selected.add(row.path) else selected.remove(row.path)
                notifyDataSetChanged()
                showButtons()
            }
            touchable(
                view,
                if (row.path in selected) rounded(colour(R.color.soft), 14) else null,
            )
            view.setOnClickListener { open(row) }
            return view
        }
    }

    private fun size(bytes: Long) = Formatter.formatShortFileSize(this, bytes)

    private fun chooseTheme() {
        val choices = listOf(Appearance.LIGHT, Appearance.DARK, Appearance.SYSTEM)
        val names = arrayOf(
            getString(R.string.theme_light),
            getString(R.string.theme_dark),
            getString(R.string.theme_system),
        )
        AlertDialog.Builder(this)
            .setTitle(R.string.theme)
            .setSingleChoiceItems(names, choices.indexOf(Appearance.chosen(this))) { dialog, which ->
                dialog.dismiss()
                if (choices[which] != Appearance.chosen(this)) {
                    Appearance.choose(this, choices[which])
                    recreate()
                }
            }
            .setNeutralButton(R.string.about) { _, _ -> about() }
            .show()
    }

    /** Version, what happens to your data, and the licence RAR support asks for. */
    private fun about() {
        val version = packageManager.getPackageInfo(packageName, 0).versionName
        AlertDialog.Builder(this)
            .setTitle("${getString(R.string.app_name)} $version")
            .setMessage(R.string.about_text)
            .setPositiveButton(R.string.ok, null)
            .setNeutralButton(R.string.privacy_policy) { _, _ ->
                runCatching {
                    startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(PRIVACY_URL)))
                }
            }
            .show()
    }

    // ---- navigation -------------------------------------------------------

    private fun show() {
        access.visibility = View.GONE
        val open = archive
        rows = if (open == null) diskRows() else archiveRows(open)
        if (open == null) {
            val atRoot = folder == Environment.getExternalStorageDirectory()
            title.text = if (atRoot) getString(R.string.storage) else folder.name
            subtitle.text = adding?.let { getString(R.string.add_to, it.file.name) }
                ?: folder.absolutePath
        } else {
            title.text = open.file.name
            val listing = open.listing
            var info = getString(
                R.string.archive_info,
                listing.getJSONArray("entries").length(),
                size(listing.getLong("total_size")),
                size(listing.getLong("stored_size")),
            )
            if (listing.getBoolean("encrypted")) info += " · " + getString(R.string.encrypted)
            if (open.folder.isNotEmpty()) info = "/${open.folder}\n$info"
            subtitle.text = info
        }
        back.visibility = if (canGoUp()) View.VISIBLE else View.GONE
        watchBack(canGoUp())
        list.visibility = View.VISIBLE
        empty.visibility = if (rows.isEmpty()) View.VISIBLE else View.GONE
        adapter.notifyDataSetChanged()
        showButtons()
    }

    private fun canGoUp() =
        archive != null || adding != null ||
            (folder != Environment.getExternalStorageDirectory() &&
                folder.parentFile?.canRead() == true)

    private fun toggleAll() {
        if (selected.size == rows.size) selected.clear()
        else selected.addAll(rows.map { it.path })
        show()
    }

    private fun showButtons() {
        buttons.removeAllViews()
        buttons.visibility = View.VISIBLE
        val open = archive
        val target = adding
        if (target != null) {
            button(R.drawable.ic_close, getString(R.string.cancel)) { finishAdding(target) }
            button(
                R.drawable.ic_add,
                counted(R.string.add, R.string.add_n),
                enabled = selected.isNotEmpty(),
                primary = true,
            ) { update(target, add = selected.toList()) }
        } else if (open == null) {
            button(
                R.drawable.ic_select,
                getString(R.string.select_all),
                enabled = rows.isNotEmpty(),
            ) { toggleAll() }
            button(
                R.drawable.ic_archive,
                counted(R.string.compress, R.string.compress_n),
                enabled = selected.isNotEmpty(),
                primary = true,
            ) { askNewArchive() }
        } else {
            button(
                R.drawable.ic_extract,
                counted(R.string.extract_all, R.string.extract_n),
                primary = true,
            ) { askDestination(open) }
            if (editable(open)) {
                button(R.drawable.ic_add, getString(R.string.add_files)) { startAdding(open) }
                button(
                    R.drawable.ic_delete,
                    counted(R.string.delete, R.string.delete_n),
                    enabled = selected.isNotEmpty(),
                    danger = true,
                ) { confirmDelete(open) }
            }
            button(R.drawable.ic_check, getString(R.string.test)) {
                startJob(job("test", open)) {}
            }
            if (open.listing.getString("format") == "kabs") {
                button(R.drawable.ic_more, getString(R.string.more)) { moreActions(open) }
            }
        }
    }

    private fun moreActions(open: OpenArchive) {
        val names = arrayOf(getString(R.string.protect_long), getString(R.string.repair_long))
        AlertDialog.Builder(this)
            .setItems(names) { _, which ->
                if (which == 0) {
                    startJob(
                        JSONObject().put("job", "protect")
                            .put("archive", open.file.path).put("percent", 5)
                    ) {}
                } else {
                    repair(open.file)
                }
            }
            .show()
    }

    private fun diskRows(): List<Row> =
        (folder.listFiles() ?: emptyArray())
            .filter { !it.name.startsWith(".") && it.path != adding?.file?.path }
            .sortedWith(compareBy({ !it.isDirectory }, { it.name.lowercase() }))
            .map {
                Row(
                    it.name, it.path, it.isDirectory,
                    if (it.isDirectory) 0 else it.length(), it.lastModified(),
                )
            }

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
                entry.getLong("mtime") * 1000,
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
        busy = true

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
                busy = false
                if (themeChanged) {
                    themeChanged = false
                    recreate()
                    return@post
                }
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

    private fun requestAccess() {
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

    private fun accessPanel(): LinearLayout {
        val lock = ImageView(this).apply {
            setImageResource(R.drawable.ic_lock)
            imageTintList = ColorStateList.valueOf(colour(R.color.accent))
        }
        val text = label(16f).apply {
            setText(R.string.access_needed)
            gravity = Gravity.CENTER
            setPadding(0, dp(16), 0, dp(20))
        }
        val allow = TextView(this).apply {
            setText(R.string.allow_access)
            textSize = 16f
            setTextColor(colour(R.color.on_accent))
            gravity = Gravity.CENTER
            setPadding(dp(28), dp(14), dp(28), dp(14))
            isClickable = true
            isFocusable = true
            setOnClickListener { requestAccess() }
        }
        touchable(allow, rounded(colour(R.color.accent), 14))
        return LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER
            setPadding(dp(32), dp(32), dp(32), dp(32))
            visibility = View.GONE
            addView(lock, LinearLayout.LayoutParams(dp(56), dp(56)))
            addView(text)
            addView(allow, LinearLayout.LayoutParams(-2, -2))
        }
    }

    private fun showAccessRequest() {
        rows = emptyList()
        adapter.notifyDataSetChanged()
        title.setText(R.string.app_name)
        subtitle.text = ""
        back.visibility = View.GONE
        watchBack(false)
        list.visibility = View.GONE
        empty.visibility = View.GONE
        buttons.visibility = View.GONE
        access.visibility = View.VISIBLE
    }
}
