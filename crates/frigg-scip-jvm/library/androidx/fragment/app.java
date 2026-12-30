package androidx.fragment.app;

class Fragment implements android.content.ComponentCallbacks, androidx.lifecycle.LifecycleOwner {
    final android.content.Context requireContext();
    final String getString(int resId);
    final String getString(int resId, Object... formatArgs);
}
