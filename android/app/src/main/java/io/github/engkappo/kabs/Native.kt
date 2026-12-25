package io.github.engkappo.kabs

/** The Rust engine. Requests and replies are JSON; see crates/kabs-android. */
object Native {
    init {
        System.loadLibrary("kabs_android")
    }

    @JvmStatic external fun run(job: String): String

    @JvmStatic external fun list(path: String, password: String): String

    @JvmStatic external fun progress(): String

    @JvmStatic external fun cancel()
}
