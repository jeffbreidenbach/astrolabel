plugins {
    // AGP 9 compiles Kotlin itself (built-in Kotlin); the Kotlin Gradle
    // plugin line only chooses which Kotlin compiler it uses.
    id("com.android.application") version "9.5.3" apply false
    id("org.jetbrains.kotlin.android") version "2.4.21" apply false
}
