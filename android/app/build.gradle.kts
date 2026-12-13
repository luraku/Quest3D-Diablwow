plugins {
    id("com.android.application")
}

android {
    namespace = "fr.quest3d"
    compileSdk = 35

    defaultConfig {
        applicationId = "fr.quest3d"
        minSdk = 30
        targetSdk = 35
        versionCode = 1
        versionName = "0.8.1"
        ndk {
            // Galaxy S26 : arm64 seulement ; `scripts/android/build.sh` ne construit que cette ABI.
            abiFilters += listOf("arm64-v8a")
        }
        // TSK-1450 : l'entree « Cata 4.4 » de l'ecran de demarrage n'existe que si la bibliotheque a Cata
        // (`scripts/android/build.sh` passe -Pquest3d.cata=true avec la feature `mobile-cata`).
        buildConfigField("boolean", "CATA", (project.findProperty("quest3d.cata") ?: "false").toString())
    }
    buildFeatures {
        buildConfig = true
    }
    buildTypes {
        release {
            isMinifyEnabled = false
            signingConfig = signingConfigs.getByName("debug")
        }
    }
    // Les assets du depot (shaders WGSL, textures de l'interface) entrent dans l'APK :
    // Bevy les lit par `AssetManager`.
    sourceSets["main"].assets.srcDirs("../../assets")
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    // Version exigee par `android-activity` 0.6.1 (Cargo.lock, README de la crate) : a changer avec elle.
    implementation("androidx.games:games-activity:4.4.0")
    // GameActivity 4.x herite d'AppCompatActivity : AppCompat (et androidx.core) doivent etre declares.
    implementation("androidx.appcompat:appcompat:1.7.0")
    implementation("androidx.core:core:1.13.1")
    // Aligne kotlin-stdlib et kotlin-stdlib-jdk8 (classes en double entre 1.8.22 et 1.6.21 sinon).
    implementation(platform("org.jetbrains.kotlin:kotlin-bom:1.8.22"))
}
