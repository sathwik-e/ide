; C++ highlights: tree-sitter-c's queries (which tree-sitter-cpp's own build
; on), then tree-sitter-cpp's, then Unreal Engine's names. Both upstream
; queries are MIT licensed:
; https://github.com/tree-sitter/tree-sitter-c/tree/master/queries
; https://github.com/tree-sitter/tree-sitter-cpp/tree/master/queries
; Changes: no catch-all `(identifier) @variable`, delimiters are
; `punctuation.delimiter`, booleans, and the Unreal section at the end.

; ---------------------------------------------------------------- C

((identifier) @constant
 (#match? @constant "^[A-Z][A-Z\\d_]*$"))

"break" @keyword
"case" @keyword
"const" @keyword
"continue" @keyword
"default" @keyword
"do" @keyword
"else" @keyword
"enum" @keyword
"extern" @keyword
"for" @keyword
"goto" @keyword
"if" @keyword
"inline" @keyword
"return" @keyword
"sizeof" @keyword
"static" @keyword
"struct" @keyword
"switch" @keyword
"typedef" @keyword
"union" @keyword
"volatile" @keyword
"while" @keyword

"#define" @keyword
"#elif" @keyword
"#else" @keyword
"#endif" @keyword
"#if" @keyword
"#ifdef" @keyword
"#ifndef" @keyword
"#include" @keyword
(preproc_directive) @keyword

"--" @operator
"-" @operator
"-=" @operator
"->" @operator
"=" @operator
"!=" @operator
"*" @operator
"&" @operator
"&&" @operator
"+" @operator
"++" @operator
"+=" @operator
"<" @operator
"==" @operator
">" @operator
"||" @operator

"." @punctuation.delimiter
";" @punctuation.delimiter

(string_literal) @string
(system_lib_string) @string
(escape_sequence) @string.escape

(null) @constant
[(true) (false)] @boolean
(number_literal) @number
(char_literal) @number

(field_identifier) @property
(statement_identifier) @label
(type_identifier) @type
(primitive_type) @type
(sized_type_specifier) @type

(call_expression
  function: (identifier) @function)
(call_expression
  function: (field_expression
    field: (field_identifier) @function))
(function_declarator
  declarator: (identifier) @function)
(preproc_function_def
  name: (identifier) @function.special)

(comment) @comment

; ---------------------------------------------------------------- C++

; Functions

(call_expression
  function: (qualified_identifier
    name: (identifier) @function))

(template_function
  name: (identifier) @function)

(template_method
  name: (field_identifier) @function)

(function_declarator
  declarator: (qualified_identifier
    name: (identifier) @function))

(function_declarator
  declarator: (field_identifier) @function)

; Types

((namespace_identifier) @type
 (#match? @type "^[A-Z]"))

(auto) @type

; Constants

(this) @variable.builtin
(null "nullptr" @constant)

; Keywords

[
 "catch"
 "class"
 "co_await"
 "co_return"
 "co_yield"
 "constexpr"
 "constinit"
 "consteval"
 "delete"
 "explicit"
 "final"
 "friend"
 "mutable"
 "namespace"
 "noexcept"
 "new"
 "override"
 "private"
 "protected"
 "public"
 "template"
 "throw"
 "try"
 "typename"
 "using"
 "concept"
 "requires"
 "virtual"
] @keyword

; Strings

(raw_string_literal) @string

; ---------------------------------------------------------------- Unreal Engine
;
; Unreal headers don't parse as plain C++ (`UCLASS()` before `class` reads
; as a call, `UPROPERTY(...)` in a class body as a declaration), so these go
; by names wherever they land. Their priority puts them over the generic
; patterns above for the same node.

; Unreal's type names: U/A/F/T/E/I/S, an uppercase letter, and a lowercase
; letter somewhere (so ALL_CAPS macros aren't types): AActor, UObject,
; FVector, TArray, TSubclassOf, EAxis, IInterface, SWidget.
((identifier) @type
 (#match? @type "^[UAFTEIS][A-Z][A-Za-z0-9_]*[a-z][A-Za-z0-9_]*$")
 (#set! priority 105))
((field_identifier) @type
 (#match? @type "^[UAFTEIS][A-Z][A-Za-z0-9_]*[a-z][A-Za-z0-9_]*$")
 (#set! priority 105))
([(identifier) (type_identifier)] @type
 (#match? @type "^(u?int(8|16|32|64)|TCHAR|ANSICHAR|WIDECHAR|UTF8CHAR|UTF16CHAR|UCS2CHAR)$")
 (#set! priority 105))

; Engine macros: logging, text, assertions, delegates, inlining, module
; exports (QGAME_API).
([(identifier) (type_identifier) (field_identifier)] @function.macro
 (#match? @function.macro "^(UE_[A-Z0-9_]+|TEXT|LOCTEXT|NSLOCTEXT|INVTEXT|LOCTEXT_NAMESPACE|FORCEINLINE|FORCENOINLINE|FORCEINLINE_DEBUGGABLE|DECLARE_[A-Za-z0-9_]+|DEFINE_[A-Z0-9_]+|IMPLEMENT_[A-Z0-9_]+|GET_MEMBER_NAME_CHECKED|GET_FUNCTION_NAME_CHECKED|SCOPE_CYCLE_COUNTER|QUICK_SCOPE_CYCLE_COUNTER|TRACE_CPUPROFILER_EVENT_SCOPE|PRAGMA_[A-Z_]+|[A-Z][A-Z0-9_]*_API)$")
 (#set! priority 110))
(call_expression
  function: (identifier) @function.macro
  (#match? @function.macro "^(check|checkf|checkSlow|checkfSlow|checkCode|checkNoEntry|checkNoReentry|checkNoRecursion|unimplemented|ensure|ensureMsgf|ensureAlways|ensureAlwaysMsgf|verify|verifyf|verifySlow)$")
  (#set! priority 110))

; With the class misread, `public:` in its body reads as a goto label.
((statement_identifier) @keyword
 (#match? @keyword "^(public|protected|private)$")
 (#set! priority 110))

; After `UENUM(...)`, `USTRUCT(...)` and the like, `enum`, `struct`, `class`
; or `public` can be read as a plain name (or `public:` as a field name).
([(identifier) (field_identifier)] @keyword
 (#match? @keyword "^(enum|struct|class|union|public|protected|private)$")
 (#set! priority 110))

; Reflection macros.
([(identifier) (type_identifier) (field_identifier)] @keyword.reflection
 (#match? @keyword.reflection "^(UCLASS|USTRUCT|UENUM|UINTERFACE|UPROPERTY|UFUNCTION|UMETA|UPARAM|UDELEGATE|GENERATED_BODY|GENERATED_UCLASS_BODY|GENERATED_USTRUCT_BODY|GENERATED_UINTERFACE_BODY|GENERATED_IINTERFACE_BODY)$")
 (#set! priority 110))

; Their specifiers: every name in the parentheses after one (strings and
; numbers keep their colors), however the parser read them.
(call_expression
  function: (identifier) @_reflection
  arguments: (argument_list [
    [(identifier) (type_identifier) (field_identifier)] @attribute.specifier
    (_ [(identifier) (type_identifier) (field_identifier)] @attribute.specifier)
    (_ (_ [(identifier) (type_identifier) (field_identifier)] @attribute.specifier))
    (_ (_ (_ [(identifier) (type_identifier) (field_identifier)] @attribute.specifier)))
    (_ (_ (_ (_ [(identifier) (type_identifier) (field_identifier)] @attribute.specifier))))
  ])
  (#match? @_reflection "^(UCLASS|USTRUCT|UENUM|UINTERFACE|UPROPERTY|UFUNCTION|UMETA|UPARAM|UDELEGATE)$")
  (#set! priority 110))
(function_declarator
  declarator: [(identifier) (field_identifier)] @_reflection
  parameters: (parameter_list [
    (_ [(identifier) (type_identifier) (field_identifier)] @attribute.specifier)
    (_ (_ [(identifier) (type_identifier) (field_identifier)] @attribute.specifier))
    (_ (_ (_ [(identifier) (type_identifier) (field_identifier)] @attribute.specifier)))
    (_ (_ (_ (_ [(identifier) (type_identifier) (field_identifier)] @attribute.specifier))))
  ])
  (#match? @_reflection "^(UCLASS|USTRUCT|UENUM|UINTERFACE|UPROPERTY|UFUNCTION|UMETA|UPARAM|UDELEGATE)$")
  (#set! priority 110))
(_
  type: (type_identifier) @_reflection
  declarator: (parenthesized_declarator [
    [(identifier) (type_identifier) (field_identifier)] @attribute.specifier
    (_ [(identifier) (type_identifier) (field_identifier)] @attribute.specifier)
    (_ (_ [(identifier) (type_identifier) (field_identifier)] @attribute.specifier))
    (_ (_ (_ [(identifier) (type_identifier) (field_identifier)] @attribute.specifier)))
  ])
  (#match? @_reflection "^(UCLASS|USTRUCT|UENUM|UINTERFACE|UPROPERTY|UFUNCTION|UMETA|UPARAM|UDELEGATE)$")
  (#set! priority 110))
; In an enum the parser can keep `Yaw UMETA(` as an error and read what's
; inside as the next enumerator: `DisplayName = "Yaw"`.
(enumerator_list
  (ERROR (identifier) @_reflection .)
  .
  (enumerator name: (identifier) @attribute.specifier)
  (#match? @_reflection "^UMETA$")
  (#set! priority 110))
; Or `Yaw UMETA(...)` reads as a field of type `Yaw`: it's a plain name.
(field_declaration
  type: (type_identifier) @variable
  declarator: (function_declarator declarator: (field_identifier) @_reflection)
  (#match? @_reflection "^UMETA$")
  (#set! priority 110))
