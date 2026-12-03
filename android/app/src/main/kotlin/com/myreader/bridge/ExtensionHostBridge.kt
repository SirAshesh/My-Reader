package com.myreader.bridge

import android.content.Context
import android.content.pm.PackageManager
import dalvik.system.DexClassLoader
import eu.kanade.tachiyomi.source.CatalogueSource
import eu.kanade.tachiyomi.source.Source
import eu.kanade.tachiyomi.source.SourceFactory
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/**
 * Native Android ART extension host invoked from Rust (`myreader-ext-bridge`) via JNI.
 * Loads Mihon `.apk` extensions directly using `DexClassLoader` without requiring system APK installation.
 */
class ExtensionHostBridge(private val appContext: Context) {
    private val extDir = File(appContext.filesDir, "mihon_extensions").apply { mkdirs() }
    private val optDir = File(appContext.codeCacheDir, "dex_opt").apply { mkdirs() }
    private val loadedSources = mutableMapOf<String, Source>()

    companion object {
        @Volatile
        private var instance: ExtensionHostBridge? = null

        fun init(context: Context) {
            val bridge = ExtensionHostBridge(context.applicationContext)
            bridge.reloadAllExtensions()
            instance = bridge
            nativeInitBridge(bridge)
        }

        @JvmStatic
        external fun nativeInitBridge(bridge: ExtensionHostBridge)
    }

    fun reloadAllExtensions() {
        loadedSources.clear()
        extDir.listFiles { f -> f.extension == "apk" }?.forEach { apk ->
            runCatching { loadApk(apk) }
        }
    }

    private fun loadApk(apkFile: File) {
        val pm = appContext.packageManager
        val pkgInfo = pm.getPackageArchiveInfo(apkFile.absolutePath, PackageManager.GET_META_DATA) ?: return
        val meta = pkgInfo.applicationInfo?.metaData ?: return
        val classNames = meta.getString("tachiyomi.extension.class") ?: return

        val loader = DexClassLoader(
            apkFile.absolutePath,
            optDir.absolutePath,
            null,
            appContext.classLoader
        )

        for (rawName in classNames.split(";")) {
            val fqcn = if (rawName.startsWith(".")) "${pkgInfo.packageName}$rawName" else rawName
            val instance = Class.forName(fqcn, false, loader).getDeclaredConstructor().newInstance()
            when (instance) {
                is Source -> loadedSources[instance.id.toString()] = instance
                is SourceFactory -> instance.createSources().forEach { s ->
                    loadedSources[s.id.toString()] = s
                }
            }
        }
    }

    fun listExtensionsJson(@Suppress("UNUSED_PARAMETER") argJson: String): String {
        val arr = JSONArray()
        extDir.listFiles { f -> f.extension == "apk" }?.forEach { apk ->
            arr.put(JSONObject().apply {
                put("pkg_name", apk.nameWithoutExtension)
                put("name", apk.nameWithoutExtension)
                put("lang", "all")
                put("version_name", "1.0")
                put("version_code", 1)
                put("is_nsfw", false)
                put("installed", true)
                put("has_update", false)
                put("source_ids", JSONArray())
            })
        }
        return arr.toString()
    }

    fun listSourcesJson(@Suppress("UNUSED_PARAMETER") argJson: String): String {
        val arr = JSONArray()
        loadedSources.values.forEach { src ->
            arr.put(JSONObject().apply {
                put("id", src.id.toString())
                put("name", src.name)
                put("lang", src.lang)
                put("backend", "AndroidDex")
                put("supports_latest", (src as? CatalogueSource)?.supportsLatest ?: false)
            })
        }
        return arr.toString()
    }

    fun installApkPathJson(argJson: String): String {
        reloadAllExtensions()
        return """{"ok":true}"""
    }

    fun uninstallExtensionJson(argJson: String): String {
        val pkg = JSONObject(argJson).optString("pkg")
        File(extDir, "$pkg.apk").delete()
        reloadAllExtensions()
        return """{"ok":true}"""
    }

    fun fetchCatalogJson(argJson: String): String {
        // Implement RxJava Observable -> blockingFirst() mapping to MangaPage JSON here
        return """{"items":[],"has_next_page":false}"""
    }

    fun fetchMangaAndChaptersJson(argJson: String): String {
        return """{"manga":{},"chapters":[]}"""
    }

    fun fetchPagesJson(argJson: String): String {
        return "[]"
    }
}
