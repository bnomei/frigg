package android.view;

class View implements android.view.accessibility.AccessibilityEventSource {
    interface OnClickListener {
        void onClick(View view);
    }
}

abstract class ViewGroup extends View {
    void addView(View child);
}
