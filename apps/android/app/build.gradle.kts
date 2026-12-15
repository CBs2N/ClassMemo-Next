import java.io.File
import java.util.Properties

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

val signingPropsFile = rootProject.file("keystore.properties")
val signingProps = Properties().apply {
    if (signingPropsFile.isFile) signingPropsFile.inputStream().use(::load)
}

fun signingValue(environmentName: String, propertyName: String): String? =
    System.getenv(environmentName) ?: signingProps.getProperty(propertyName)

val configuredKeystore = System.getenv("CLASSMEMO_ANDROID_KEYSTORE")
    ?: signingProps.getProperty("storeFile", "keystore/classmemo-release.jks")
val releaseKeystore = File(configuredKeystore).let {
    if (it.isAbsolute) it else rootProject.file(configuredKeystore)
}

android {
    namespace = "com.cbs2n.classmemo.android"
    compileSdk = 35
    buildToolsVersion = "35.0.0"

    defaultConfig {
        applicationId = "com.cbs2n.classmemo.android"
        minSdk = 26
        targetSdk = 35
        versionCode = 20
        versionName = "3.6.30"

        // 服务器地址默认值：**只在「站内分发版」构建时注入**（-Pclassmemo.defaultBase=...），
        // 公开版恒为空串 —— 公开仓库与公开 APK 里都不出现真实地址。
        //
        // 老版本把地址写死在 BuildConfig 里，升级后老用户的地址就没了；
        // 站内版在编译期带上地址，升级后仍然可用，公开版则需要用户手填。
        val defaultBase = (project.findProperty("classmemo.defaultBase") as String?)
            ?: System.getenv("CLASSMEMO_DEFAULT_BASE")
            ?: ""
        val defaultBaseEscaped = defaultBase.replace("\\", "\\\\").replace("\"", "\\\"")
        buildConfigField("String", "APP_DEFAULT_BASE", "\"$defaultBaseEscaped\"")

        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    signingConfigs {
        if (releaseKeystore.isFile) {
            create("release") {
                storeFile = releaseKeystore
                storePassword = signingValue("CLASSMEMO_ANDROID_STORE_PASSWORD", "storePassword")
                keyAlias = signingValue("CLASSMEMO_ANDROID_KEY_ALIAS", "keyAlias")
                keyPassword = signingValue("CLASSMEMO_ANDROID_KEY_PASSWORD", "keyPassword")
            }
        }
    }

    buildTypes {
        debug {
            applicationIdSuffix = ".debug"
            versionNameSuffix = "-debug"
        }
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
            if (releaseKeystore.isFile) {
                signingConfig = signingConfigs.getByName("release")
            }
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions {
        jvmTarget = "17"
    }

    buildFeatures {
        buildConfig = true
        viewBinding = true
    }

    packaging {
        resources.excludes += setOf(
            "META-INF/AL2.0",
            "META-INF/LGPL2.1",
        )
    }

    lint {
        abortOnError = true
        checkReleaseBuilds = true
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.appcompat:appcompat:1.7.0")
    implementation("androidx.activity:activity-ktx:1.10.0")
    implementation("androidx.swiperefreshlayout:swiperefreshlayout:1.1.0")
    implementation("androidx.webkit:webkit:1.12.1")

    testImplementation("junit:junit:4.13.2")
}
