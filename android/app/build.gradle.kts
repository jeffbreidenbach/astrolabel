plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "dev.astrolabe.app"
    compileSdk = 36
    ndkVersion = "30.0.16248370"

    defaultConfig {
        applicationId = "dev.astrolabe.app"
        minSdk = 26
        targetSdk = 36
        versionCode = 69
        versionName = "0.69"
        ndk {
            abiFilters += listOf("arm64-v8a", "armeabi-v7a", "x86_64")
        }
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

// Builds the Rust decoder (../astrolabe-android) into src/main/jniLibs.
// Needs: rustup targets for Android, `cargo install cargo-ndk`, and the NDK
// (ANDROID_NDK_HOME, or installed through the SDK manager).
val cargoNdk by tasks.registering(Exec::class) {
    workingDir = rootProject.projectDir.parentFile
    // Android Studio rarely has ~/.cargo/bin on its PATH.
    val cargoBin = File(System.getProperty("user.home"), ".cargo/bin/cargo")
    val cargo = if (cargoBin.exists()) cargoBin.absolutePath else "cargo"
    doFirst {
        environment("ANDROID_NDK_HOME", android.ndkDirectory.absolutePath)
        environment("PATH", cargoBin.parent + File.pathSeparator + System.getenv("PATH"))
    }
    commandLine(
        cargo, "ndk",
        "-t", "arm64-v8a", "-t", "armeabi-v7a", "-t", "x86_64",
        "-o", project.file("src/main/jniLibs").absolutePath,
        "build", "--release", "-p", "astrolabe-android",
    )
}
tasks.named("preBuild") { dependsOn(cargoNdk) }

dependencies {
    val camerax = "1.7.0"
    implementation("androidx.camera:camera-core:$camerax")
    implementation("androidx.camera:camera-camera2:$camerax")
    implementation("androidx.camera:camera-lifecycle:$camerax")
    implementation("androidx.camera:camera-view:$camerax")
    implementation("androidx.activity:activity-ktx:1.10.1")
    implementation("androidx.core:core-ktx:1.16.0")
}
