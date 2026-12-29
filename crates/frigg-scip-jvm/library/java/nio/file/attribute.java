package java.nio.file.attribute;

interface FileAttribute<T> { String name(); T value(); }
interface BasicFileAttributes { FileTime lastModifiedTime(); FileTime lastAccessTime(); FileTime creationTime(); boolean isRegularFile(); boolean isDirectory(); boolean isSymbolicLink(); boolean isOther(); long size(); Object fileKey(); }
interface PosixFileAttributes extends BasicFileAttributes { java.util.Set<PosixFilePermission> permissions(); }
class FileTime implements Comparable<FileTime> { static FileTime fromMillis(long value); static FileTime from(java.time.Instant value); static FileTime from(long value, java.util.concurrent.TimeUnit unit); long toMillis(); java.time.Instant toInstant(); long to(java.util.concurrent.TimeUnit unit); int compareTo(FileTime other); }
enum PosixFilePermission { OWNER_READ, OWNER_WRITE, OWNER_EXECUTE, GROUP_READ, GROUP_WRITE, GROUP_EXECUTE, OTHERS_READ, OTHERS_WRITE, OTHERS_EXECUTE }
class PosixFilePermissions { static java.util.Set<PosixFilePermission> fromString(String text); static FileAttribute<java.util.Set<PosixFilePermission>> asFileAttribute(java.util.Set<PosixFilePermission> permissions); }
