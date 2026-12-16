plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
}

// Release signing comes from environment variables (set by GitHub Actions
// from repository secrets). Without them, release builds use the debug key.
val releaseKeystore: String? = System.getenv("ARTHA_KEYSTORE")

android {
    namespace = "tech.chaitalks.arthasastra"
    compileSdk {
        version = release(36)
    }

    defaultConfig {
        applicationId = "tech.chaitalks.arthasastra"
        minSdk = 26
        targetSdk = 36
        // Bump both for every release: merging a new versionName to main
        // publishes a GitHub release with the APK.
        versionCode = 2
        versionName = "1.1.0"
    }

    signingConfigs {
        if (releaseKeystore != null) {
            create("release") {
                storeFile = file(releaseKeystore)
                storePassword = System.getenv("ARTHA_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("ARTHA_KEY_ALIAS")
                keyPassword = System.getenv("ARTHA_KEY_PASSWORD")
            }
        }
    }

    buildTypes {
        release {
            signingConfig = signingConfigs.findByName("release") ?: signingConfigs.getByName("debug")
            isMinifyEnabled = false
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_11
        targetCompatibility = JavaVersion.VERSION_11
    }
    buildFeatures {
        compose = true
        buildConfig = true
    }
}

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.lifecycle.runtime.ktx)
    implementation(libs.androidx.activity.compose)

    val composeBom = platform(libs.androidx.compose.bom)
    implementation(composeBom)
    implementation(libs.androidx.ui)
    implementation(libs.androidx.ui.graphics)
    implementation(libs.androidx.ui.tooling.preview)
    implementation(libs.androidx.material3)
    debugImplementation(libs.androidx.ui.tooling)
}
