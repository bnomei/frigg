package kotlin.io

import java.io.*
import java.nio.charset.Charset

fun println()
fun println(message: Any?)
fun println(message: Int)
fun println(message: Long)
fun println(message: Byte)
fun println(message: Short)
fun println(message: Char)
fun println(message: Boolean)
fun println(message: Float)
fun println(message: Double)
fun println(message: CharArray)
fun print(message: Any?)
fun print(message: Int)
fun print(message: Long)
fun print(message: Byte)
fun print(message: Short)
fun print(message: Char)
fun print(message: Boolean)
fun print(message: Float)
fun print(message: Double)
fun print(message: CharArray)
fun readLine(): String?
fun readln(): String
fun <T : Closeable?, R> T.use(block: (T) -> R): R
fun File.readText(charset: Charset = Charsets.UTF_8): String
fun File.writeText(text: String, charset: Charset = Charsets.UTF_8)
fun File.appendText(text: String, charset: Charset = Charsets.UTF_8)
fun File.readBytes(): ByteArray
fun File.writeBytes(array: ByteArray)
fun File.readLines(charset: Charset = Charsets.UTF_8): List<String>
fun File.forEachLine(charset: Charset = Charsets.UTF_8, action: (line: String) -> Unit)
fun <T> File.useLines(charset: Charset = Charsets.UTF_8, block: (Sequence<String>) -> T): T
fun File.inputStream(): FileInputStream
fun File.outputStream(): FileOutputStream
fun File.reader(charset: Charset = Charsets.UTF_8): InputStreamReader
fun File.writer(charset: Charset = Charsets.UTF_8): OutputStreamWriter
fun File.bufferedReader(charset: Charset = Charsets.UTF_8, bufferSize: Int = 8): BufferedReader
fun File.bufferedWriter(charset: Charset = Charsets.UTF_8, bufferSize: Int = 8): BufferedWriter
fun File.printWriter(charset: Charset = Charsets.UTF_8): PrintWriter
fun File.resolve(relative: String): File
fun File.resolve(relative: File): File
fun File.resolveSibling(relative: String): File
fun File.resolveSibling(relative: File): File
fun File.relativeTo(base: File): File
fun File.toRelativeString(base: File): String
fun File.walk(direction: FileWalkDirection = null!!): FileTreeWalk
fun File.walkTopDown(): FileTreeWalk
fun File.walkBottomUp(): FileTreeWalk
fun File.deleteRecursively(): Boolean
fun File.copyTo(target: File, overwrite: Boolean = false, bufferSize: Int = 8): File
fun File.copyRecursively(target: File, overwrite: Boolean = false, onError: (File, IOException) -> OnErrorAction = null!!): Boolean
fun File.startsWith(other: File): Boolean
fun File.startsWith(other: String): Boolean
fun File.endsWith(other: String): Boolean
fun File.endsWith(other: File): Boolean
val File.extension: String
val File.nameWithoutExtension: String
val File.invariantSeparatorsPath: String
class FileTreeWalk : Sequence<File> { fun maxDepth(depth: Int): FileTreeWalk; fun onEnter(function: (File) -> Boolean): FileTreeWalk }
fun InputStream.readBytes(): ByteArray
fun InputStream.copyTo(out: OutputStream, bufferSize: Int = 8): Long
fun InputStream.reader(charset: Charset = Charsets.UTF_8): InputStreamReader
fun InputStream.bufferedReader(charset: Charset = Charsets.UTF_8): BufferedReader
fun InputStream.buffered(bufferSize: Int = 8): BufferedInputStream
fun OutputStream.buffered(bufferSize: Int = 8): BufferedOutputStream
fun OutputStream.writer(charset: Charset = Charsets.UTF_8): OutputStreamWriter
fun OutputStream.bufferedWriter(charset: Charset = Charsets.UTF_8): BufferedWriter
fun ByteArray.inputStream(): ByteArrayInputStream
fun Reader.readText(): String
fun Reader.readLines(): List<String>
fun Reader.buffered(bufferSize: Int = 8): BufferedReader
fun Reader.forEachLine(action: (String) -> Unit)
fun <T> Reader.useLines(block: (Sequence<String>) -> T): T
fun Reader.copyTo(out: Writer, bufferSize: Int = 8): Long
fun Writer.buffered(bufferSize: Int = 8): BufferedWriter
fun BufferedReader.lineSequence(): Sequence<String>
fun String.byteInputStream(charset: Charset = Charsets.UTF_8): ByteArrayInputStream
fun String.reader(): StringReader
fun java.net.URL.readText(charset: Charset = Charsets.UTF_8): String
fun java.net.URL.readBytes(): ByteArray
fun InputStream.readBytes(estimatedSize: Int = 0): ByteArray
