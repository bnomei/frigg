package java.lang.annotation;

interface Annotation {
    Class<? extends Annotation> annotationType();
    boolean equals(Object other);
    int hashCode();
    String toString();
}
enum ElementType { TYPE, FIELD, METHOD, PARAMETER, CONSTRUCTOR, LOCAL_VARIABLE, ANNOTATION_TYPE, PACKAGE, TYPE_PARAMETER, TYPE_USE, MODULE, RECORD_COMPONENT }
enum RetentionPolicy { SOURCE, CLASS, RUNTIME }
@interface Documented {}
@interface Inherited {}
@interface Retention { RetentionPolicy value(); }
@interface Target { ElementType[] value(); }
@interface Repeatable { Class<? extends Annotation> value(); }
