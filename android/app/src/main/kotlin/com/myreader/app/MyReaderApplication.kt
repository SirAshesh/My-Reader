package com.myreader.app

import android.app.Application
import com.myreader.bridge.ExtensionHostBridge

class MyReaderApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        System.loadLibrary("myreader_app")
        ExtensionHostBridge.init(this)
    }
}
