plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

// The native library is built first:
//   cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 \
//     -o android/app/src/main/jniLibs build --release -p kabs-android

val kabsVersion = (findProperty("kabsVersion") as String?) ?: "0.3.0"
val keystore: String? = System.getenv("KABS_KEYSTORE_FILE")

android {
    namespace = "io.github.engkappo.kabs"
    compileSdk = 36

    defaultConfig {
        applicationId = "io.github.engkappo.kabs"
        minSdk = 26
        targetSdk = 36
        val (major, minor, patch) = kabsVersion.split(".").map { it.toInt() }
        versionCode = major * 10000 + minor * 100 + patch
        versionName = kabsVersion
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    signingConfigs {
        if (keystore != null) {
            create("release") {
                storeFile = file(keystore)
                storePassword = System.getenv("KABS_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("KABS_KEY_ALIAS")
                keyPassword = System.getenv("KABS_KEYSTORE_PASSWORD")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            // Without a private key the build is signed with a throwaway debug key.
            signingConfig = signingConfigs.getByName(if (keystore != null) "release" else "debug")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions {
        jvmTarget = "17"
    }
}

dependencies {
    androidTestImplementation("androidx.test.ext:junit:1.2.1")
    androidTestImplementation("androidx.test:runner:1.6.2")
    androidTestImplementation("androidx.test.uiautomator:uiautomator:2.3.0")
}
