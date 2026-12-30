package androidx.preference;

abstract class PreferenceFragmentCompat extends androidx.fragment.app.Fragment {}

class Preference {}

abstract class TwoStatePreference extends Preference {
    boolean isChecked();
    void setChecked(boolean checked);
}
