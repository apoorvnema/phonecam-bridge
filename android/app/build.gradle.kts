plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "io.github.apoorvnema.phonecambridge"
    compileSdk = 35

    defaultConfig {
        applicationId = "io.github.apoorvnema.phonecambridge"
        minSdk = 29 // Android 10 is the minimum supported version (mandatory).
        targetSdk = 35
        // Keep in sync with COMPANION_VERSION_CODE in crates/stream/src/session.rs.
        versionCode = 3
        versionName = "0.2.1"
    }

    buildTypes {
        release {
            isMinifyEnabled = false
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
    // No AndroidX: the companion stays tiny and depends only on the platform.
    testImplementation("junit:junit:4.13.2")
}
