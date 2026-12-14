# R8 rules for the release build (on top of proguard-android-optimize.txt).

# The Rust decoder (astrolabel-android) exports JNI symbols named
# Java_org_jab_astrolabe_<Class>_<method>, so the classes holding the
# `external fun` declarations and those methods must keep their names.
# The Rust side never calls back into Kotlin, so nothing else is needed.
-keepclasseswithmembernames,includedescriptorclasses class org.jab.astrolabe.** {
    native <methods>;
}

# Readable crash stack traces in Play Console (R8 still renames everything
# else; the mapping file in the bundle restores the names).
-keepattributes SourceFile,LineNumberTable
-renamesourcefileattribute SourceFile
