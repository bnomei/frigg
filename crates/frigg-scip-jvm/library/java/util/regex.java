package java.util.regex;

import java.util.function.*;
import java.util.stream.Stream;

class Pattern implements java.io.Serializable {
    static int CASE_INSENSITIVE, MULTILINE, DOTALL, UNICODE_CASE, COMMENTS, LITERAL, UNIX_LINES, CANON_EQ, UNICODE_CHARACTER_CLASS;
    static Pattern compile(String pattern);
    static Pattern compile(String pattern, int flags);
    static boolean matches(String pattern, CharSequence text);
    static String quote(String text);
    String pattern();
    int flags();
    Matcher matcher(CharSequence text);
    String[] split(CharSequence text);
    String[] split(CharSequence text, int limit);
    Stream<String> splitAsStream(CharSequence text);
    Predicate<String> asPredicate();
    Predicate<String> asMatchPredicate();
}
interface MatchResult { int start(); int start(int group); default int start(String a) {} int end(); int end(int group); default int end(String a) {} String group(); String group(int group); default String group(String a) {} int groupCount(); }
class Matcher implements MatchResult {
    boolean matches();
    boolean find();
    boolean find(int start);
    boolean lookingAt();
    boolean hitEnd();
    String group(String name);
    String group();
    String group(int a);
    int start(String name);
    int start();
    int start(int a);
    int end(String name);
    int end();
    int end(int a);
    Matcher reset();
    Matcher reset(CharSequence text);
    Matcher region(int start, int end);
    Matcher usePattern(Pattern pattern);
    Matcher useTransparentBounds(boolean value);
    Matcher useAnchoringBounds(boolean value);
    String replaceAll(String by);
    String replaceAll(Function<MatchResult, String> by);
    String replaceFirst(String by);
    String replaceFirst(Function<MatchResult, String> a);
    Matcher appendReplacement(StringBuffer to, String by);
    Matcher appendReplacement(StringBuilder to, String by);
    StringBuffer appendTail(StringBuffer to);
    StringBuilder appendTail(StringBuilder to);
    static String quoteReplacement(String text);
    MatchResult toMatchResult();
    Stream<MatchResult> results();
    Pattern pattern();
}
class PatternSyntaxException extends IllegalArgumentException { PatternSyntaxException(String message, String pattern, int index) {} String getDescription(); int getIndex(); String getPattern(); }
