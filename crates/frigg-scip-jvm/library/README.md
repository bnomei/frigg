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
| `androidx` | AndroidX `fragment` 1.8.7 and `preference` 1.2.1 |
| `rikka` | RikkaX `core-ktx` 1.4.1 and `recyclerview-adapter` 1.3.0 |

`android/content.java` describes the two Android `Context.getString` overloads used for resources.
`android/os.java` describes the public API of
[`FileObserver`](https://developer.android.com/reference/android/os/FileObserver).

`kotlin/numbers.kt` and `kotlin/builtin.kt` describe what the language builds in, for which there are no
such classes.

Lombok has no file here. The names that its annotations make are in [`src/lombok.rs`](../src/lombok.rs).
They were compared with the code that Lombok 1.18.49 makes from the examples in its own tests.
