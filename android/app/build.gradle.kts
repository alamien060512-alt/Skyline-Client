plugins {
    id("com.android.application")
}

val repo = rootDir.parentFile

/** The Java verifier must match the crate version in Cargo.lock. */
val verifierVersion = providers.fileContents(layout.projectDirectory.file("../../Cargo.lock")).asText.map { lock ->
    Regex("name = \"rustls-platform-verifier-android\"\\s+version = \"([^\"]+)\"").find(lock)?.groupValues?.get(1)
        ?: error("rustls-platform-verifier-android is missing from Cargo.lock")
}

android {
    namespace = "com.rustbedrock.client"
    compileSdk = 35
    ndkVersion = "27.2.12479018"

    defaultConfig {
        applicationId = "com.rustbedrock.client"
        minSdk = 26
        targetSdk = 35
        versionCode = 1
        versionName = "0.1.0"
        ndk { abiFilters += "arm64-v8a" }
    }

    // Set these variables to sign with your own key; otherwise the local debug key is used so the
    // APK installs, but a build from another machine cannot update it.
    val store = System.getenv("RUSTBEDROCK_KEYSTORE")
    signingConfigs {
        if (store != null) {
            create("release") {
                storeFile = file(store)
                storePassword = System.getenv("RUSTBEDROCK_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("RUSTBEDROCK_KEY_ALIAS")
                keyPassword = System.getenv("RUSTBEDROCK_KEY_PASSWORD")
            }
        }
    }
    buildTypes {
        release {
            isMinifyEnabled = false
            signingConfig = signingConfigs.getByName(if (store != null) "release" else "debug")
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    implementation(verifierVersion.map { "org.rustls:rustls-platform-verifier:$it" })
    // The verifier is written in Kotlin but its package does not declare the runtime.
    implementation("org.jetbrains.kotlin:kotlin-stdlib:2.1.20")
}

/** Builds librustbedrock.so and, through build.rs, the launcher icons. Needs `cargo-ndk`. */
val cargoNdk by tasks.registering(Exec::class) {
    group = "build"
    description = "Compiles the Rust library for Android"
    workingDir = repo
    environment("ANDROID_NDK_HOME", android.ndkDirectory.absolutePath)
    commandLine("cargo", "ndk", "-t", "arm64-v8a", "-P", "26", "-o", file("src/main/jniLibs").absolutePath, "build", "--release", "--lib", "--locked")
}
tasks.named("preBuild") { dependsOn(cargoNdk) }
