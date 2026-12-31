package android.content;

abstract class Context {
    abstract Context getApplicationContext();
    final String getString(int resId);
    final String getString(int resId, Object... formatArgs);
}
