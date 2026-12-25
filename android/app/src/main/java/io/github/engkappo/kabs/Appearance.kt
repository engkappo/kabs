package io.github.engkappo.kabs

import android.content.Context

/** The colour theme the user picked. Light until they choose otherwise. */
object Appearance {
    const val LIGHT = "light"
    const val DARK = "dark"
    const val SYSTEM = "system"

    private fun store(context: Context) =
        context.getSharedPreferences("kabs", Context.MODE_PRIVATE)

    fun chosen(context: Context): String = store(context).getString("theme", null) ?: LIGHT

    fun choose(context: Context, theme: String) {
        store(context).edit().putString("theme", theme).apply()
    }
}
