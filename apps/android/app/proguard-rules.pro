# WebView 只执行站内页面脚本，不暴露 @JavascriptInterface。
# 保留行号便于线上崩溃定位，但隐藏原始源文件名。
-keepattributes SourceFile,LineNumberTable
-renamesourcefileattribute SourceFile
