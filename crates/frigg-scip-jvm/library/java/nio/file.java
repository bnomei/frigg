package java.nio.file;

import java.io.*;
import java.net.URI;
import java.nio.charset.Charset;
import java.nio.file.attribute.*;
import java.util.*;
import java.util.function.BiPredicate;
import java.util.stream.Stream;

interface Path extends Comparable<Path>, Iterable<Path>, Watchable {
    static Path of(String first, String... rest) {}
    static Path of(URI uri) {}
    FileSystem getFileSystem();
    boolean isAbsolute();
    Path getRoot();
    Path getFileName();
    Path getParent();
    int getNameCount();
    Path getName(int index);
    Path subpath(int start, int end);
    boolean startsWith(Path other);
    boolean startsWith(String other);
    boolean endsWith(Path other);
    boolean endsWith(String other);
    Path normalize();
    Path resolve(Path other);
    Path resolve(String other);
    Path resolveSibling(Path other);
    Path resolveSibling(String other);
    Path relativize(Path other);
    URI toUri();
    Path toAbsolutePath();
    Path toRealPath(LinkOption... options);
    File toFile();
}
interface Watchable {}
class Paths { static Path get(String first, String... rest); static Path get(URI uri); }
class Files {
    static InputStream newInputStream(Path path, OpenOption... options);
    static OutputStream newOutputStream(Path path, OpenOption... options);
    static BufferedReader newBufferedReader(Path path);
    static BufferedReader newBufferedReader(Path path, Charset charset);
    static BufferedWriter newBufferedWriter(Path path, OpenOption... options);
    static BufferedWriter newBufferedWriter(Path path, Charset charset, OpenOption... options);
    static DirectoryStream<Path> newDirectoryStream(Path path);
    static DirectoryStream<Path> newDirectoryStream(Path path, String pattern);
    static DirectoryStream<Path> newDirectoryStream(Path a, DirectoryStream.Filter<? super Path> b);
    static Path createFile(Path path, FileAttribute<?>... attributes);
    static Path createDirectory(Path path, FileAttribute<?>... attributes);
    static Path createDirectories(Path path, FileAttribute<?>... attributes);
    static Path createTempFile(String prefix, String suffix, FileAttribute<?>... attributes);
    static Path createTempFile(Path directory, String prefix, String suffix, FileAttribute<?>... attributes);
    static Path createTempDirectory(String prefix, FileAttribute<?>... attributes);
    static Path createTempDirectory(Path directory, String prefix, FileAttribute<?>... attributes);
    static Path createSymbolicLink(Path path, Path to, FileAttribute<?>... attributes);
    static Path createLink(Path path, Path to);
    static void delete(Path path);
    static boolean deleteIfExists(Path path);
    static Path copy(Path from, Path to, CopyOption... options);
    static long copy(InputStream from, Path to, CopyOption... options);
    static long copy(Path from, OutputStream to);
    static Path move(Path from, Path to, CopyOption... options);
    static Path readSymbolicLink(Path path);
    static boolean isSameFile(Path one, Path other);
    static boolean isHidden(Path path);
    static String probeContentType(Path path);
    static <A extends BasicFileAttributes> A readAttributes(Path path, Class<A> type, LinkOption... options);
    static Map<String, Object> readAttributes(Path a, String b, LinkOption... c);
    static FileTime getLastModifiedTime(Path path, LinkOption... options);
    static Path setLastModifiedTime(Path path, FileTime time);
    static boolean isSymbolicLink(Path path);
    static boolean isDirectory(Path path, LinkOption... options);
    static boolean isRegularFile(Path path, LinkOption... options);
    static boolean isReadable(Path path);
    static boolean isWritable(Path path);
    static boolean isExecutable(Path path);
    static boolean exists(Path path, LinkOption... options);
    static boolean notExists(Path path, LinkOption... options);
    static long size(Path path);
    static byte[] readAllBytes(Path path);
    static String readString(Path path);
    static String readString(Path path, Charset charset);
    static List<String> readAllLines(Path path);
    static List<String> readAllLines(Path path, Charset charset);
    static Path write(Path path, byte[] bytes, OpenOption... options);
    static Path write(Path path, Iterable<? extends CharSequence> lines, OpenOption... options);
    static Path write(Path path, Iterable<? extends CharSequence> lines, Charset charset, OpenOption... options);
    static Path writeString(Path path, CharSequence text, OpenOption... options);
    static Path writeString(Path path, CharSequence text, Charset charset, OpenOption... options);
    static Stream<Path> list(Path path);
    static Stream<Path> walk(Path path, FileVisitOption... options);
    static Stream<Path> walk(Path path, int depth, FileVisitOption... options);
    static Stream<Path> find(Path path, int depth, BiPredicate<Path, BasicFileAttributes> condition, FileVisitOption... options);
    static Stream<String> lines(Path path);
    static Stream<String> lines(Path path, Charset charset);
    static Path walkFileTree(Path path, FileVisitor<? super Path> visitor);
    static Path walkFileTree(Path a, Set<FileVisitOption> b, int c, FileVisitor<? super Path> d);
}
interface OpenOption {}
interface CopyOption {}
enum StandardOpenOption implements OpenOption { READ, WRITE, APPEND, TRUNCATE_EXISTING, CREATE, CREATE_NEW, DELETE_ON_CLOSE, SPARSE, SYNC, DSYNC }
enum StandardCopyOption implements CopyOption { REPLACE_EXISTING, COPY_ATTRIBUTES, ATOMIC_MOVE }
enum LinkOption implements OpenOption, CopyOption { NOFOLLOW_LINKS }
enum FileVisitOption { FOLLOW_LINKS }
enum FileVisitResult { CONTINUE, TERMINATE, SKIP_SUBTREE, SKIP_SIBLINGS }
interface FileVisitor<T> { FileVisitResult preVisitDirectory(T directory, BasicFileAttributes attributes); FileVisitResult visitFile(T file, BasicFileAttributes attributes); FileVisitResult visitFileFailed(T file, IOException error); FileVisitResult postVisitDirectory(T directory, IOException error); }
class SimpleFileVisitor<T> implements FileVisitor<T> { SimpleFileVisitor() {} }
interface DirectoryStream<T> extends Closeable, Iterable<T> { interface Filter<T> { boolean accept(T value); } }
abstract class FileSystem implements Closeable { Path getPath(String first, String... rest); String getSeparator(); Iterable<Path> getRootDirectories(); boolean isOpen(); boolean isReadOnly(); PathMatcher getPathMatcher(String pattern); }
class FileSystems { static FileSystem getDefault(); static FileSystem newFileSystem(URI uri, Map<String, ?> settings); static FileSystem newFileSystem(Path path, ClassLoader loader); static FileSystem newFileSystem(Path a); static FileSystem newFileSystem(Path a, Map<String, ?> b); static FileSystem newFileSystem(Path a, Map<String, ?> b, ClassLoader c); static FileSystem newFileSystem(URI a, Map<String, ?> b, ClassLoader c); }
interface PathMatcher { boolean matches(Path path); }
class FileSystemException extends IOException { FileSystemException(String file) {} FileSystemException(String file, String other, String reason) {} String getFile(); String getReason(); }
class NoSuchFileException extends FileSystemException { NoSuchFileException(String file) {} NoSuchFileException(String a, String b, String c) {} }
class FileAlreadyExistsException extends FileSystemException { FileAlreadyExistsException(String file) {} FileAlreadyExistsException(String a, String b, String c) {} }
class DirectoryNotEmptyException extends FileSystemException { DirectoryNotEmptyException(String file) {} }
class NotDirectoryException extends FileSystemException { NotDirectoryException(String file) {} }
class AccessDeniedException extends FileSystemException { AccessDeniedException(String file) {} AccessDeniedException(String a, String b, String c) {} }
class InvalidPathException extends IllegalArgumentException {}
