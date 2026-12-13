// TSK-1002 : projet Android de Quest3D (Galaxy S26, arm64-v8a). La bibliotheque Rust est produite
// par `scripts/android/build.sh` dans `app/src/main/jniLibs`.
pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}
dependencyResolutionManagement {
    repositories {
        google()
        mavenCentral()
    }
}
rootProject.name = "Quest3D"
include(":app")
