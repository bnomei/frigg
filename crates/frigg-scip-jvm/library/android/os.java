package android.os;

import java.io.File;
import java.util.List;

interface IBinder {}
class Binder implements IBinder {}
interface IInterface {}

interface Parcelable {
    int describeContents();
    void writeToParcel(android.os.Parcel dest, int flags);
}

abstract class FileObserver {
    static final int ACCESS, MODIFY, ATTRIB, CLOSE_WRITE, CLOSE_NOWRITE, OPEN;
    static final int MOVED_FROM, MOVED_TO, CREATE, DELETE, DELETE_SELF, MOVE_SELF, ALL_EVENTS;

    FileObserver(String path) {}
    FileObserver(String path, int mask) {}
    FileObserver(File file) {}
    FileObserver(File file, int mask) {}
    FileObserver(List<File> files) {}
    FileObserver(List<File> files, int mask) {}
    abstract void onEvent(int event, String path);
    void startWatching();
    void stopWatching();
}
