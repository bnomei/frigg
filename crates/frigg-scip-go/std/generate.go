// Writes std.txt: what the resolver has to know about the standard library. On linux/amd64:
//
//	CGO_ENABLED=1 go run std/generate.go > std/std.txt
//
// The first line is the version of Go. The resolver takes build tags such as go1.27 from it.
//
// Only what can lead back to code of a project is written: types with their exported fields and
// methods, generic functions, and names with a type of their own. Everything else that a file
// takes from the standard library cannot mention a type of the project.
package main

import (
	"bufio"
	"fmt"
	"go/importer"
	"go/token"
	"go/types"
	"os"
	"os/exec"
	"runtime"
	"sort"
	"strings"
)

type writer struct {
	out     strings.Builder
	own     *types.Package
	imports map[string]bool
}

func (w *writer) qualifier(other *types.Package) string {
	if other == w.own {
		return ""
	}
	w.imports[other.Path()] = true
	return other.Name()
}

func isInternal(path string) bool {
	return strings.Contains("/"+path+"/", "/internal/") || strings.HasPrefix(path, "vendor/")
}

// text writes a type. Types of internal packages cannot be named by a project.
func (w *writer) text(t types.Type) string {
	return types.TypeString(t, w.qualifier)
}

func (w *writer) tuple(tuple *types.Tuple, isVariadic bool) string {
	var parts []string
	for i := range tuple.Len() {
		t := tuple.At(i).Type()
		if isVariadic && i == tuple.Len()-1 {
			if slice, ok := t.(*types.Slice); ok {
				parts = append(parts, "..."+w.text(slice.Elem()))
				continue
			}
		}
		parts = append(parts, w.text(t))
	}
	return "(" + strings.Join(parts, ",") + ")"
}

func (w *writer) signature(s *types.Signature) string {
	text := w.tuple(s.Params(), s.Variadic())
	if s.Results().Len() > 0 {
		text += w.tuple(s.Results(), false)
	}
	return text
}

func (w *writer) typeParameters(list *types.TypeParamList, withConstraints bool) string {
	if list.Len() == 0 {
		return ""
	}
	var parts []string
	for i := range list.Len() {
		text := list.At(i).Obj().Name()
		if withConstraints {
			text += " " + w.text(list.At(i).Constraint())
		}
		parts = append(parts, text)
	}
	return "[" + strings.Join(parts, ",") + "]"
}

func (w *writer) typeName(name *types.TypeName) {
	if name.IsAlias() {
		alias, _ := name.Type().(*types.Alias)
		target := name.Type()
		var parameters *types.TypeParamList
		if alias != nil {
			target, parameters = alias.Rhs(), alias.TypeParams()
		}
		if named, ok := target.(*types.Named); !ok || !isInternal(named.Obj().Pkg().Path()) {
			fmt.Fprintf(&w.out, "type %s%s = %s\n", name.Name(), w.typeParameters(parameters, true), w.text(target))
			return
		}
	}
	named, ok := types.Unalias(name.Type()).(*types.Named)
	if !ok {
		return
	}
	fmt.Fprintf(&w.out, "type %s%s ", name.Name(), w.typeParameters(named.TypeParams(), true))
	switch under := named.Underlying().(type) {
	case *types.Struct:
		w.out.WriteString("struct{")
		for i := range under.NumFields() {
			field := under.Field(i)
			if !field.Exported() {
				continue
			}
			if field.Embedded() {
				fmt.Fprintf(&w.out, "%s;", w.text(field.Type()))
			} else {
				fmt.Fprintf(&w.out, "%s %s;", field.Name(), w.text(field.Type()))
			}
		}
		w.out.WriteString("}\n")
	case *types.Interface:
		w.out.WriteString("interface{")
		for i := range under.NumEmbeddeds() {
			fmt.Fprintf(&w.out, "%s;", w.text(under.EmbeddedType(i)))
		}
		for i := range under.NumExplicitMethods() {
			method := under.ExplicitMethod(i)
			fmt.Fprintf(&w.out, "%s%s;", method.Name(), w.signature(method.Signature()))
		}
		w.out.WriteString("}\n")
	default:
		w.out.WriteString(w.text(under) + "\n")
	}
	if types.IsInterface(named) {
		return
	}
	// Also what comes from an embedded type without an exported name.
	methods := types.NewMethodSet(types.NewPointer(named))
	for i := range methods.Len() {
		method := methods.At(i)
		if !method.Obj().Exported() {
			continue
		}
		if len(method.Index()) > 1 {
			field := named.Underlying().(*types.Struct).Field(method.Index()[0])
			if field.Exported() {
				continue
			}
		}
		signature := method.Type().(*types.Signature)
		receiver := name.Name() + w.typeParameters(signature.RecvTypeParams(), false)
		if signature.RecvTypeParams().Len() == 0 && named.TypeParams().Len() > 0 {
			receiver = name.Name() + w.typeParameters(named.TypeParams(), false)
		}
		fmt.Fprintf(&w.out, "func(*%s)%s%s%s\n", receiver, method.Obj().Name(),
			w.typeParameters(signature.TypeParams(), true), w.signature(signature))
	}
}

func hasOwnType(t types.Type) bool {
	named, ok := types.Unalias(t).(*types.Named)
	return ok && named.Obj().Pkg() != nil
}

func (w *writer) object(object types.Object) {
	switch object := object.(type) {
	case *types.TypeName:
		w.typeName(object)
	case *types.Func:
		signature := object.Signature()
		if signature.TypeParams().Len() > 0 {
			fmt.Fprintf(&w.out, "func %s%s%s\n", object.Name(),
				w.typeParameters(signature.TypeParams(), true), w.signature(signature))
		}
	}
}

func (w *writer) names(scope *types.Scope, keyword string, isWanted func(types.Object) bool) {
	byType := map[string][]string{}
	for _, name := range scope.Names() {
		object := scope.Lookup(name)
		if object.Exported() && isWanted(object) && hasOwnType(object.Type()) {
			text := w.text(object.Type())
			byType[text] = append(byType[text], name)
		}
	}
	var all []string
	for text := range byType {
		all = append(all, text)
	}
	sort.Strings(all)
	for _, text := range all {
		fmt.Fprintf(&w.out, "%s %s %s\n", keyword, strings.Join(byType[text], ","), text)
	}
}

// The compiler knows this package by itself.
const unsafeText = `//unsafe
package unsafe
type Pointer struct{}
func Slice[T any,N any](*T,N)([]T)
func SliceData[T any]([]T)(*T)
`

func main() {
	listed, err := exec.Command("go", "list", "std").Output()
	if err != nil {
		panic(err)
	}
	out := bufio.NewWriter(os.Stdout)
	defer out.Flush()
	// Without the number of the patch, as in go1.27.5.
	fmt.Fprintln(out, strings.Join(strings.Split(runtime.Version(), ".")[:2], "."))
	out.WriteString(unsafeText)
	source := importer.ForCompiler(token.NewFileSet(), "source", nil)
	for _, path := range strings.Fields(string(listed)) {
		if isInternal(path) || path == "unsafe" {
			continue
		}
		own, err := source.Import(path)
		if err != nil {
			panic(err)
		}
		w := &writer{own: own, imports: map[string]bool{}}
		for _, name := range own.Scope().Names() {
			if object := own.Scope().Lookup(name); object.Exported() {
				w.object(object)
			}
		}
		w.names(own.Scope(), "const", func(o types.Object) bool { _, ok := o.(*types.Const); return ok })
		w.names(own.Scope(), "var", func(o types.Object) bool { _, ok := o.(*types.Var); return ok })
		fmt.Fprintf(out, "//%s\npackage %s\n", path, own.Name())
		var imports []string
		for other := range w.imports {
			imports = append(imports, other)
		}
		sort.Strings(imports)
		for _, other := range imports {
			fmt.Fprintf(out, "import %q\n", other)
		}
		out.WriteString(w.out.String())
	}
}
