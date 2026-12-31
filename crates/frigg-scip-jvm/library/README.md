# What Frigg knows about the libraries of Java and Kotlin

These files describe the classes and functions that Java and Kotlin code uses most, so that Frigg can
follow types through them: `names.stream().map(..)` leads back to a class of the project only if it is
known what `stream()` and `map` return. The files are compiled into this crate, see
[`src/library.rs`](../src/library.rs).

They were written for this crate and have its license. They hold declarations only: names, parameters
and types. No source text, comment or documentation of a library was copied. Where a file has all
members of a class, a tool wrote them down from the compiled class, not from its source.

They are not complete, and some declarations differ from the real ones on purpose. Members can be
written as extensions, similar overloads as one function, and a default value or a body only says that
there is one.

| Files | Compared with the compiled classes of |
| --- | --- |
| `java`, `javax` | JDK 21 (21.0.13), by reflection |
| `kotlin`, except for `test.kt` | `kotlin-stdlib` 2.4.21, by its Kotlin metadata |
| `kotlin/test.kt` | `kotlin-test` 2.3.21 |
| `kotlinx`, except for `test.kt` | `kotlinx-coroutines-core` 1.9.0 |
| `kotlinx/test.kt` | `kotlinx-coroutines-test` 1.10.2 |
| `androidx/fragment`, `androidx/preference.java` | AndroidX `fragment` 1.8.7 and `preference` 1.2.1 |
| `androidx/room3.kt` | AndroidX `room3-runtime-jvm` 3.0.3 |
| `rikka` | RikkaX `core-ktx` 1.4.1 and `recyclerview-adapter` 1.3.0 |

`androidx/activity.kt` and `android/app.java` model the ancestry of
[`ComponentActivity`](https://developer.android.com/reference/kotlin/androidx/activity/ComponentActivity)
through `Activity` to `Context`, including `Activity.onCreate`.
`androidx/appcompat/app.java` and `androidx/fragment/app.java` connect
[`AppCompatActivity`](https://developer.android.com/reference/androidx/appcompat/app/AppCompatActivity)
through `FragmentActivity` to `ComponentActivity`.
`android/app.java` identifies [`ActivityManager.RunningTaskInfo`](https://developer.android.com/reference/android/app/ActivityManager.RunningTaskInfo) in overloaded callbacks.
`android/content.java` describes the two Android `Context.getString` overloads used for resources
and gives Kotlin's `context.applicationContext` the `Context` result type of
[`getApplicationContext()`](https://developer.android.com/reference/android/content/Context#getApplicationContext()).
`android/net.java` gives [`Uri.parse`](https://developer.android.com/reference/android/net/Uri#parse(java.lang.String)) its `Uri` result type.
`android/os.java` describes the public API of
[`FileObserver`](https://developer.android.com/reference/android/os/FileObserver) and identifies
[`Binder`](https://developer.android.com/reference/android/os/Binder), `IBinder` and `IInterface`
so Kotlin calls to `Stub.asInterface` can link to the project's Java methods.
It also lists the two methods of [`Parcelable`](https://developer.android.com/reference/android/os/Parcelable)
so lookup on implementing classes need not allow for unknown inherited overloads.
`android/view.java` describes
[`View.OnClickListener`](https://developer.android.com/reference/android/view/View.OnClickListener)
so anonymous handlers can capture enclosing fields and locals. The unmodeled `AccessibilityEventSource`
keeps lookup through `View` itself open.
`android/widget.java` connects
[`LinearLayout`](https://developer.android.com/reference/android/widget/LinearLayout) to `View` through
[`ViewGroup`](https://developer.android.com/reference/android/view/ViewGroup) so Kotlin subclasses can
refer to `OnClickListener` without an import. `ViewGroup.addView(View)` keeps calls on these layouts
from being mistaken for calls to a project's `addView` overload.
`androidx/lifecycle.kt` describes the public and protected methods of
[`ViewModel`](https://developer.android.com/reference/kotlin/androidx/lifecycle/ViewModel)
and gives its `viewModelScope` extension the type `CoroutineScope` for calls to `launch`.
Its [`Observer<T>`](https://developer.android.com/reference/kotlin/androidx/lifecycle/Observer)
callback takes a value of type `T` without introducing an implicit receiver.
`androidx/compose/runtime.kt` describes Compose
[`State` and its `getValue` extension](https://developer.android.com/reference/kotlin/androidx/compose/runtime/State).
Together with `androidx/compose/ui/platform.kt` it gives `LocalContext.current` the type `Context`.
`androidx/compose/material3.kt` and `androidx/compose/ui/graphics.kt` follow
`MaterialTheme.colorScheme.background` through `Color.toArgb()` to `Int`.
`androidx/lifecycle/compose.kt` describes the `StateFlow` overload of
[`collectAsStateWithLifecycle`](https://developer.android.com/reference/kotlin/androidx/lifecycle/compose/collectAsStateWithLifecycle.composable)
that takes an optional `LifecycleOwner`.
`androidx/hilt/lifecycle/viewmodel/compose.kt` describes the assisted-creation overload of
[`hiltViewModel`](https://developer.android.com/reference/kotlin/androidx/hilt/lifecycle/viewmodel/compose/hiltViewModel.composable)
so its callback receives the specified factory type.
`androidx/room3.kt` gives `withReadTransaction` and `withWriteTransaction` blocks their
`TransactionScope` receiver so lookup can distinguish its members from imported properties.

`kotlin/numbers.kt` and `kotlin/builtin.kt` describe what the language builds in, for which there are no
such classes.

Lombok has no file here. The names that its annotations make are in [`src/lombok.rs`](../src/lombok.rs).
They were compared with the code that Lombok 1.18.49 makes from the examples in its own tests.
