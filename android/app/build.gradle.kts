import java.util.Properties

plugins {
    id("com.android.application")
}

// Release signing is read from android/keystore.properties (not checked in):
//   storeFile=/path/to/release.jks
//   keyAlias=...
// Supply the password only for the build:
//   read -rs KEYSTORE_PASSWORD && export KEYSTORE_PASSWORD
//   ./gradlew assembleRelease
// KEY_PASSWORD defaults to the store password (the norm for PKCS12 keystores).
val keystoreProps = Properties().apply {
    val f = rootProject.file("keystore.properties")
    if (f.exists()) f.inputStream().use { load(it) }
}
val storePass: String? = keystoreProps.getProperty("storePassword") ?: System.getenv("KEYSTORE_PASSWORD")
val keyPass: String? = keystoreProps.getProperty("keyPassword") ?: System.getenv("KEY_PASSWORD") ?: storePass
val canSignRelease = keystoreProps.getProperty("storeFile") != null && storePass != null

android {
    namespace = "org.jab.astrolabe"
    compileSdk = 37
    ndkVersion = "30.0.16248370"

    defaultConfig {
        applicationId = "org.jab.astrolabe"
        minSdk = 26
        targetSdk = 37
        versionCode = 128
        versionName = "0.128"
        ndk {
            abiFilters += listOf("arm64-v8a", "armeabi-v7a", "x86_64")
        }
    }

    signingConfigs {
        create("release") {
            if (canSignRelease) {
                storeFile = file(keystoreProps.getProperty("storeFile"))
                storePassword = storePass
                keyAlias = keystoreProps.getProperty("keyAlias")
                keyPassword = keyPass
            }
        }
    }

    buildTypes {
        debug {
            // Lets a debug build be installed alongside the release app.
            applicationIdSuffix = ".debug"
        }
        release {
            if (canSignRelease) {
                signingConfig = signingConfigs.getByName("release")
            }
            // R8: Play requires DEX optimization for new versions from Feb 2027.
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}

// Builds the Rust decoder (../astrolabel-android) into src/main/jniLibs.
// Needs: rustup targets for Android, `cargo install cargo-ndk`, and the NDK
// (ANDROID_NDK_HOME, or installed through the SDK manager).
val cargoNdk = tasks.register<Exec>("cargoNdk") {
    workingDir = rootProject.projectDir.parentFile
    // Android Studio rarely has ~/.cargo/bin on its PATH.
    val cargoBin = File(System.getProperty("user.home"), ".cargo/bin/cargo")
    val cargo = if (cargoBin.exists()) cargoBin.absolutePath else "cargo"
    val ndkDir = androidComponents.sdkComponents.ndkDirectory
    doFirst {
        environment("ANDROID_NDK_HOME", ndkDir.get().asFile.absolutePath)
        environment("PATH", cargoBin.parent + File.pathSeparator + System.getenv("PATH"))
    }
    // `./gradlew assembleDebug -Pprivate`: the private mask (see README), a
    // cfg flag passed as a Cargo config value so cargo-ndk's own flags stay.
    val private = if (project.hasProperty("private")) listOf("--config", "build.rustflags=[\"--cfg\", \"astrolabel_private\"]") else emptyList()
    commandLine(
        listOf(
            cargo, "ndk",
            "-t", "arm64-v8a", "-t", "armeabi-v7a", "-t", "x86_64",
            "-o", project.file("src/main/jniLibs").absolutePath,
            "build", "--release", "-p", "astrolabel-android",
        ) + private,
    )
}
tasks.named("preBuild") { dependsOn(cargoNdk) }

dependencies {
    val camerax = "1.7.0"
    implementation("androidx.camera:camera-core:$camerax")
    implementation("androidx.camera:camera-camera2:$camerax")
    implementation("androidx.camera:camera-lifecycle:$camerax")
    implementation("androidx.camera:camera-view:$camerax")
    implementation("androidx.activity:activity-ktx:1.13.0")
    implementation("androidx.core:core-ktx:1.19.1")
    constraints {
        // camera-view asks only for appcompat 1.1.0 (and through it fragment
        // 1.1.0), which Play flags as outdated. Ship current versions instead.
        implementation("androidx.appcompat:appcompat:1.8.0")
        implementation("androidx.fragment:fragment:1.9.1")
    }
}
