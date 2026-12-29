Encoding :: {}.{
	FieldName(_shape) :: { index : U64, name : Str, name_len : U64 }.{
		FieldNames(_shape) :: {}.{
			rename_fields : FieldNames(_shape), (Str -> Str) -> FieldNames(_shape)
			shortest_name : FieldNames(_shape) -> U64
			longest_name : FieldNames(_shape) -> U64
			iter : FieldNames(_shape) -> Iter(FieldName(_shape))
			for_size : FieldNames(_shape), U64 -> Iter(FieldName(_shape))
		}
		name : FieldName(_shape) -> Str
	}
	ParseTagUnionSpec(_shape, _encoding, _state, _err) :: {}.{
		parse : ParseTagUnionSpec(_shape, _encoding, _state, _err), { tag : Str, encoding : _encoding, state : _state, start_payloads : _state, U64 -> Try(_state, _err), next_payload : _state, U64, U64 -> Try(_state, _err), finish_payloads : _state, U64 -> Try(_state, _err), missing : _err, } -> Try({ value : _shape, rest : _state }, _err)
	}
	JsonState :: [Input(Str)]
	JsonEncodeState :: { output : List(U8) }
	JsonContainerEncodeState :: { output : List(U8), needs_comma : Bool }
	Json :: {}.{
		parse_str : JsonEncoding, JsonState -> Try({ value : Str, rest : JsonState }, [InvalidJson(Str)])
		parse_bool : JsonEncoding, JsonState -> Try({ value : Bool, rest : JsonState }, [InvalidJson(Str)])
		parse_u8 : JsonEncoding, JsonState -> Try({ value : U8, rest : JsonState }, [InvalidJson(Str)])
		parse_i8 : JsonEncoding, JsonState -> Try({ value : I8, rest : JsonState }, [InvalidJson(Str)])
		parse_u16 : JsonEncoding, JsonState -> Try({ value : U16, rest : JsonState }, [InvalidJson(Str)])
		parse_i16 : JsonEncoding, JsonState -> Try({ value : I16, rest : JsonState }, [InvalidJson(Str)])
		parse_u32 : JsonEncoding, JsonState -> Try({ value : U32, rest : JsonState }, [InvalidJson(Str)])
		parse_i32 : JsonEncoding, JsonState -> Try({ value : I32, rest : JsonState }, [InvalidJson(Str)])
		parse_u64 : JsonEncoding, JsonState -> Try({ value : U64, rest : JsonState }, [InvalidJson(Str)])
		parse_i64 : JsonEncoding, JsonState -> Try({ value : I64, rest : JsonState }, [InvalidJson(Str)])
		parse_u128 : JsonEncoding, JsonState -> Try({ value : U128, rest : JsonState }, [InvalidJson(Str)])
		parse_i128 : JsonEncoding, JsonState -> Try({ value : I128, rest : JsonState }, [InvalidJson(Str)])
		parse_dec : JsonEncoding, JsonState -> Try({ value : Dec, rest : JsonState }, [InvalidJson(Str)])
		parse_f32 : JsonEncoding, JsonState -> Try({ value : F32, rest : JsonState }, [InvalidJson(Str)])
		parse_f64 : JsonEncoding, JsonState -> Try({ value : F64, rest : JsonState }, [InvalidJson(Str)])
		parse_null : JsonEncoding, JsonState -> Try(JsonState, [InvalidJson(Str)])
		parse_list_start : JsonEncoding, JsonState -> Try([Counted({ len : U64, rest : JsonState }), Uncounted(JsonState)], [InvalidJson(Str)])
		parse_list_next : JsonEncoding, JsonState -> Try([Item(JsonState), Done(JsonState)], [InvalidJson(Str)])
		parse_list_after_item : JsonEncoding, JsonState -> Try([Continue(JsonState), Done(JsonState)], [InvalidJson(Str)])
		parse_tuple_start : JsonEncoding, JsonState, U64 -> Try(JsonState, [InvalidJson(Str)])
		parse_tuple_next : JsonEncoding, JsonState, U64, U64 -> Try(JsonState, [InvalidJson(Str)])
		parse_tuple_end : JsonEncoding, JsonState, U64 -> Try(JsonState, [InvalidJson(Str)])
		encode_str : JsonEncoding, Str, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_bool : JsonEncoding, Bool, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_u8 : JsonEncoding, U8, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_i8 : JsonEncoding, I8, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_u16 : JsonEncoding, U16, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_i16 : JsonEncoding, I16, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_u32 : JsonEncoding, U32, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_i32 : JsonEncoding, I32, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_u64 : JsonEncoding, U64, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_i64 : JsonEncoding, I64, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_u128 : JsonEncoding, U128, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_i128 : JsonEncoding, I128, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_dec : JsonEncoding, Dec, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_f32 : JsonEncoding, F32, JsonEncodeState -> Try(JsonEncodeState, [Infinity, NaN, NegativeInfinity])
		encode_f64 : JsonEncoding, F64, JsonEncodeState -> Try(JsonEncodeState, [Infinity, NaN, NegativeInfinity])
		encode_null : JsonEncoding, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_tag : JsonEncoding, JsonEncodeState, Str, U64, (JsonContainerEncodeState, (JsonContainerEncodeState, (JsonEncodeState -> Try(JsonEncodeState, err)) -> Try(JsonContainerEncodeState, err)) -> Try(JsonContainerEncodeState, err)) -> Try(JsonEncodeState, err)
		encode_record : JsonEncoding, JsonEncodeState, U64, (JsonContainerEncodeState, (JsonContainerEncodeState, Str, (JsonEncodeState -> Try(JsonEncodeState, err)) -> Try(JsonContainerEncodeState, err)) -> Try(JsonContainerEncodeState, err)) -> Try(JsonEncodeState, err)
		encode_tuple : JsonEncoding, JsonEncodeState, U64, (JsonContainerEncodeState, (JsonContainerEncodeState, (JsonEncodeState -> Try(JsonEncodeState, err)) -> Try(JsonContainerEncodeState, err)) -> Try(JsonContainerEncodeState, err)) -> Try(JsonEncodeState, err)
		encode_list : JsonEncoding, JsonEncodeState, U64, (JsonContainerEncodeState, (JsonContainerEncodeState, (JsonEncodeState -> Try(JsonEncodeState, err)) -> Try(JsonContainerEncodeState, err)) -> Try(JsonContainerEncodeState, err)) -> Try(JsonEncodeState, err)
		encode_dict : JsonEncoding, JsonEncodeState, U64, (JsonContainerEncodeState, (JsonContainerEncodeState, (JsonEncodeState -> Try(JsonEncodeState, err)), (JsonEncodeState -> Try(JsonEncodeState, err)) -> Try(JsonContainerEncodeState, err)) -> Try(JsonContainerEncodeState, err)) -> Try(JsonEncodeState, err)
		to_str : a -> Str where [a.Encodable([])]
		to_str_try : a -> Try(Str, err) where [a.Encodable(err)]
		parse : Str -> Try(a, [InvalidJson(Str)]) where [a.Parseable([InvalidJson(Str)])]
		parse_trailing_commas : Str -> Try(a, [InvalidJson(Str)]) where [a.Parseable([InvalidJson(Str)])]
		parser_camel : () -> (Str -> Try(a, [InvalidJson(Str)])) where [a.Parseable([InvalidJson(Str)])]
		invalid_json : {} -> [InvalidJson(Str)]
		wrong_kind : JsonEncoding, Str, Str -> [InvalidJson(Str)]
		wrong_number : JsonEncoding, Str, Str -> [InvalidJson(Str)]
		json_value_kind : JsonEncoding, Str -> Try([String, Number(Str), Boolean, Null, List, Object], [InvalidJson(Str)])
		json_kind_description : [String, Number(Str), Boolean, Null, List, Object] -> Str
		wrong_item_count : JsonEncoding, U64, U64, Str -> [InvalidJson(Str)]
		json_item_count : U64 -> Str
		parse_json_bool : JsonEncoding, Str -> Try({ value : Bool, rest : JsonState }, [InvalidJson(Str)])
		parse_json_null : JsonEncoding, Str -> Try(JsonState, [InvalidJson(Str)])
		parse_list_start_from_json : JsonEncoding, Str -> Try([Counted({ len : U64, rest : JsonState }), Uncounted(JsonState)], [InvalidJson(Str)])
		parse_list_next_from_json : Str -> Try([Item(JsonState), Done(JsonState)], [InvalidJson(Str)])
		parse_list_after_item_from_json : JsonEncoding, Str -> Try([Continue(JsonState), Done(JsonState)], [InvalidJson(Str)])
		parse_tuple_start_from_json : JsonEncoding, Str, U64 -> Try(JsonState, [InvalidJson(Str)])
		parse_tuple_next_from_json : JsonEncoding, Str, U64, U64 -> Try(JsonState, [InvalidJson(Str)])
		parse_tuple_end_from_json : JsonEncoding, Str, U64 -> Try(JsonState, [InvalidJson(Str)])
		parse_json_number_prefix : JsonEncoding, Str, Str, (Str -> { err : U8, rest : Str, value : a }), (Str -> Bool) -> Try({ value : a, rest : JsonState }, [InvalidJson(Str)])
		parse_json_number : JsonEncoding, Str, Str, (Str -> Try(a, [BadNumStr])) -> Try({ value : a, rest : JsonState }, [InvalidJson(Str)])
		dec_from_json_number : Str -> Try(Dec, [BadNumStr])
		split_json_number_exponent : Str -> Try({ mantissa : Str, exponent : Str }, [NotFound])
		dec_from_json_exponent_parts : Str, Str -> Try(Dec, [BadNumStr])
		json_dec_digits_are_zero : Str -> Bool
		trim_json_dec_leading_zeros : Str, I64 -> { digits : Str, point : I64 }
		normalize_json_dec_digits : Bool, Str, I64 -> Try(Str, [BadNumStr])
		take_json_key : Str -> Try({ value : Str, rest : JsonState }, [InvalidJson(Str)])
		parse_json_key_unsigned_int : Str, (Str -> Try(a, [BadNumStr])) -> Try({ value : a, rest : JsonState }, [InvalidJson(Str)])
		parse_json_key_signed_int : Str, (Str -> Try(a, [BadNumStr])) -> Try({ value : a, rest : JsonState }, [InvalidJson(Str)])
		parse_json_key_number : Str, (Str -> Try(a, [BadNumStr])) -> Try({ value : a, rest : JsonState }, [InvalidJson(Str)])
		encode_json_number : Str, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		write_record_field : JsonContainerEncodeState, Str, (JsonEncodeState -> Try(JsonEncodeState, err)) -> Try(JsonContainerEncodeState, err)
		write_dict_entry : JsonContainerEncodeState, (JsonEncodeState -> Try(JsonEncodeState, err)), (JsonEncodeState -> Try(JsonEncodeState, err)) -> Try(JsonContainerEncodeState, err)
		write_sequence_item : JsonContainerEncodeState, (JsonEncodeState -> Try(JsonEncodeState, err)) -> Try(JsonContainerEncodeState, err)
		append_json_string_bytes : List(U8), Str -> List(U8)
		append_json_string : List(U8), Bool, Str, Bool -> List(U8)
		append_json_escape : List(U8), U8 -> List(U8)
		hex_digit_byte : U8 -> U8
		parse_record_start_from_json : JsonEncoding, Str -> Try([Counted({ len : U64, rest : JsonState }), Uncounted(JsonState)], [InvalidJson(Str)])
		parse_record_field_from_json : Str -> Try( [ Field({ field : FieldName(_shape), rest : JsonState }), TryField({ name : Str, rest : JsonState }), TryFieldCaseless({ name : Str, rest : JsonState }), Continue(JsonState), Done(JsonState), ], [InvalidJson(Str)], )
		parse_record_after_field_from_json : JsonEncoding, Str -> Try([Continue(JsonState), Done(JsonState)], [InvalidJson(Str)])
		parse_json_object_key : Str -> Try({ name : Str, rest : JsonState }, [InvalidJson(Str)])
		snake_to_camel : Str -> Str
		upper_first_ascii : Str -> Str
		skip_json_value : JsonEncoding, JsonState -> Try(JsonState, [InvalidJson(Str)])
		skip_json_object_key : Str, U64 -> Try(U64, [InvalidJson(Str)])
		parse_tag_union_from_json : Str, JsonEncoding, ParseTagUnionSpec(a, JsonEncoding, JsonState, [InvalidJson(Str)]) -> Try({ value : a, rest : JsonState }, [InvalidJson(Str)])
		start_string_tag_payloads : JsonState, U64 -> Try(JsonState, [InvalidJson(Str)])
		next_string_tag_payload : JsonState, U64, U64 -> Try(JsonState, [InvalidJson(Str)])
		finish_string_tag_payloads : JsonState, U64 -> Try(JsonState, [InvalidJson(Str)])
		start_object_tag_payloads : JsonEncoding, JsonState, U64 -> Try(JsonState, [InvalidJson(Str)])
		next_object_tag_payload : JsonEncoding, JsonState, U64, U64 -> Try(JsonState, [InvalidJson(Str)])
		finish_object_tag_payloads : JsonEncoding, JsonState, U64 -> Try(JsonState, [InvalidJson(Str)])
		finish_tag_payload : JsonEncoding, a, Str -> Try({ value : a, rest : JsonState }, [InvalidJson(Str)])
		consume_empty_json_object : Str -> Try({ after : Str }, [InvalidJson(Str)])
		is_json_scalar : Str -> Bool
		is_json_number : Str -> Bool
		is_json_u64_literal : Str -> Bool
		is_json_unsigned_int_literal : Str -> Bool
		is_json_signed_int_literal : Str -> Bool
		is_json_digit : U8 -> Bool
		is_json_digit_one_to_nine : U8 -> Bool
		is_json_exponent_marker : U8 -> Bool
		is_json_sign : U8 -> Bool
		split_json_string_tail : Str -> Try({ value : Str, after : Str }, [InvalidJson(Str)])
		split_json_scalar_tail : Str -> Try({ value : Str, after : Str }, [InvalidJson(Str)])
	}
	JsonEncoding :: [Default, CamelCase, TrailingCommas].{
		rename_field : JsonEncoding, Str -> Str
		allows_trailing_commas : JsonEncoding -> Bool
		parse_str : JsonEncoding, JsonState -> Try({ value : Str, rest : JsonState }, [InvalidJson(Str)])
		parse_bool : JsonEncoding, JsonState -> Try({ value : Bool, rest : JsonState }, [InvalidJson(Str)])
		parse_u8 : JsonEncoding, JsonState -> Try({ value : U8, rest : JsonState }, [InvalidJson(Str)])
		parse_i8 : JsonEncoding, JsonState -> Try({ value : I8, rest : JsonState }, [InvalidJson(Str)])
		parse_u16 : JsonEncoding, JsonState -> Try({ value : U16, rest : JsonState }, [InvalidJson(Str)])
		parse_i16 : JsonEncoding, JsonState -> Try({ value : I16, rest : JsonState }, [InvalidJson(Str)])
		parse_u32 : JsonEncoding, JsonState -> Try({ value : U32, rest : JsonState }, [InvalidJson(Str)])
		parse_i32 : JsonEncoding, JsonState -> Try({ value : I32, rest : JsonState }, [InvalidJson(Str)])
		parse_u64 : JsonEncoding, JsonState -> Try({ value : U64, rest : JsonState }, [InvalidJson(Str)])
		parse_i64 : JsonEncoding, JsonState -> Try({ value : I64, rest : JsonState }, [InvalidJson(Str)])
		parse_u128 : JsonEncoding, JsonState -> Try({ value : U128, rest : JsonState }, [InvalidJson(Str)])
		parse_i128 : JsonEncoding, JsonState -> Try({ value : I128, rest : JsonState }, [InvalidJson(Str)])
		parse_dec : JsonEncoding, JsonState -> Try({ value : Dec, rest : JsonState }, [InvalidJson(Str)])
		parse_f32 : JsonEncoding, JsonState -> Try({ value : F32, rest : JsonState }, [InvalidJson(Str)])
		parse_f64 : JsonEncoding, JsonState -> Try({ value : F64, rest : JsonState }, [InvalidJson(Str)])
		parse_null : JsonEncoding, JsonState -> Try(JsonState, [InvalidJson(Str)])
		parse_list_start : JsonEncoding, JsonState -> Try([Counted({ len : U64, rest : JsonState }), Uncounted(JsonState)], [InvalidJson(Str)])
		parse_list_next : JsonEncoding, JsonState -> Try([Item(JsonState), Done(JsonState)], [InvalidJson(Str)])
		parse_list_after_item : JsonEncoding, JsonState -> Try([Continue(JsonState), Done(JsonState)], [InvalidJson(Str)])
		parse_tuple_start : JsonEncoding, JsonState, U64 -> Try(JsonState, [InvalidJson(Str)])
		parse_tuple_next : JsonEncoding, JsonState, U64, U64 -> Try(JsonState, [InvalidJson(Str)])
		parse_tuple_end : JsonEncoding, JsonState, U64 -> Try(JsonState, [InvalidJson(Str)])
		parse_record_start : JsonEncoding, JsonState -> Try([Counted({ len : U64, rest : JsonState }), Uncounted(JsonState)], [InvalidJson(Str)])
		parse_record_field : JsonEncoding, FieldName.FieldNames(_shape), JsonState -> Try( [ Field({ field : FieldName(_shape), rest : JsonState }), TryField({ name : Str, rest : JsonState }), TryFieldCaseless({ name : Str, rest : JsonState }), Continue(JsonState), Done(JsonState), ], [InvalidJson(Str)], )
		parse_record_after_field : JsonEncoding, JsonState -> Try([Continue(JsonState), Done(JsonState)], [InvalidJson(Str)])
		parse_dict_start : JsonEncoding, JsonState -> Try([Counted({ len : U64, rest : JsonState }), Uncounted(JsonState)], [InvalidJson(Str)])
		parse_dict_next : JsonEncoding, JsonState -> Try([Entry(JsonState), Done(JsonState)], [InvalidJson(Str)])
		parse_dict_after_key : JsonEncoding, JsonState -> Try(JsonState, [InvalidJson(Str)])
		parse_dict_after_entry : JsonEncoding, JsonState -> Try([Continue(JsonState), Done(JsonState)], [InvalidJson(Str)])
		skip_record_field : JsonEncoding, JsonState -> Try(JsonState, [InvalidJson(Str)])
		invalid_value : JsonEncoding, JsonState -> [InvalidJson(Str)]
		missing_field : JsonEncoding, Str -> [InvalidJson(Str)]
		parse_tag_union : JsonEncoding, ParseTagUnionSpec(a, JsonEncoding, JsonState, [InvalidJson(Str)]), JsonState -> Try({ value : a, rest : JsonState }, [InvalidJson(Str)])
		encode_tag : JsonEncodeState, Str, U64, (JsonContainerEncodeState, (JsonContainerEncodeState, (JsonEncodeState -> Try(JsonEncodeState, err)) -> Try(JsonContainerEncodeState, err)) -> Try(JsonContainerEncodeState, err)) -> Try(JsonEncodeState, err)
		encode_record : JsonEncodeState, U64, (JsonContainerEncodeState, (JsonContainerEncodeState, Str, (JsonEncodeState -> Try(JsonEncodeState, err)) -> Try(JsonContainerEncodeState, err)) -> Try(JsonContainerEncodeState, err)) -> Try(JsonEncodeState, err)
		encode_tuple : JsonEncodeState, U64, (JsonContainerEncodeState, (JsonContainerEncodeState, (JsonEncodeState -> Try(JsonEncodeState, err)) -> Try(JsonContainerEncodeState, err)) -> Try(JsonContainerEncodeState, err)) -> Try(JsonEncodeState, err)
		encode_list : JsonEncodeState, U64, (JsonContainerEncodeState, (JsonContainerEncodeState, (JsonEncodeState -> Try(JsonEncodeState, err)) -> Try(JsonContainerEncodeState, err)) -> Try(JsonContainerEncodeState, err)) -> Try(JsonEncodeState, err)
		encode_dict : JsonEncodeState, U64, (JsonContainerEncodeState, (JsonContainerEncodeState, (JsonEncodeState -> Try(JsonEncodeState, err)), (JsonEncodeState -> Try(JsonEncodeState, err)) -> Try(JsonContainerEncodeState, err)) -> Try(JsonContainerEncodeState, err)) -> Try(JsonEncodeState, err)
		encode_str : Str, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_bool : Bool, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_u8 : U8, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_i8 : I8, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_u16 : U16, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_i16 : I16, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_u32 : U32, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_i32 : I32, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_u64 : U64, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_i64 : I64, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_u128 : U128, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_i128 : I128, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_dec : Dec, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_f32 : F32, JsonEncodeState -> Try(JsonEncodeState, [Infinity, NaN, NegativeInfinity])
		encode_f64 : F64, JsonEncodeState -> Try(JsonEncodeState, [Infinity, NaN, NegativeInfinity])
		encode_null : JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		parse_key_str : JsonEncoding, JsonState -> Try({ value : Str, rest : JsonState }, [InvalidJson(Str)])
		parse_key_bool : JsonEncoding, JsonState -> Try({ value : Bool, rest : JsonState }, [InvalidJson(Str)])
		parse_key_u8 : JsonEncoding, JsonState -> Try({ value : U8, rest : JsonState }, [InvalidJson(Str)])
		parse_key_i8 : JsonEncoding, JsonState -> Try({ value : I8, rest : JsonState }, [InvalidJson(Str)])
		parse_key_u16 : JsonEncoding, JsonState -> Try({ value : U16, rest : JsonState }, [InvalidJson(Str)])
		parse_key_i16 : JsonEncoding, JsonState -> Try({ value : I16, rest : JsonState }, [InvalidJson(Str)])
		parse_key_u32 : JsonEncoding, JsonState -> Try({ value : U32, rest : JsonState }, [InvalidJson(Str)])
		parse_key_i32 : JsonEncoding, JsonState -> Try({ value : I32, rest : JsonState }, [InvalidJson(Str)])
		parse_key_u64 : JsonEncoding, JsonState -> Try({ value : U64, rest : JsonState }, [InvalidJson(Str)])
		parse_key_i64 : JsonEncoding, JsonState -> Try({ value : I64, rest : JsonState }, [InvalidJson(Str)])
		parse_key_u128 : JsonEncoding, JsonState -> Try({ value : U128, rest : JsonState }, [InvalidJson(Str)])
		parse_key_i128 : JsonEncoding, JsonState -> Try({ value : I128, rest : JsonState }, [InvalidJson(Str)])
		parse_key_dec : JsonEncoding, JsonState -> Try({ value : Dec, rest : JsonState }, [InvalidJson(Str)])
		parse_key_f32 : JsonEncoding, JsonState -> Try({ value : F32, rest : JsonState }, [InvalidJson(Str)])
		parse_key_f64 : JsonEncoding, JsonState -> Try({ value : F64, rest : JsonState }, [InvalidJson(Str)])
		encode_key_str : JsonEncoding, Str, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_key_bool : JsonEncoding, Bool, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_key_u8 : JsonEncoding, U8, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_key_i8 : JsonEncoding, I8, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_key_u16 : JsonEncoding, U16, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_key_i16 : JsonEncoding, I16, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_key_u32 : JsonEncoding, U32, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_key_i32 : JsonEncoding, I32, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_key_u64 : JsonEncoding, U64, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_key_i64 : JsonEncoding, I64, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_key_u128 : JsonEncoding, U128, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_key_i128 : JsonEncoding, I128, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_key_dec : JsonEncoding, Dec, JsonEncodeState -> Try(JsonEncodeState, _never_fails)
		encode_key_f32 : JsonEncoding, F32, JsonEncodeState -> Try(JsonEncodeState, [Infinity, NaN, NegativeInfinity])
		encode_key_f64 : JsonEncoding, F64, JsonEncodeState -> Try(JsonEncodeState, [Infinity, NaN, NegativeInfinity])
	}
	HttpHeaderState :: { raw : Str }
	HttpHeaderEncoding :: [Caseless].{
		rename_field : HttpHeaderEncoding, Str -> Str
		missing_field : HttpHeaderEncoding, Str -> [BadHeader, MissingHeader(Str)]
		parse_str : HttpHeaderEncoding, HttpHeaderState -> Try({ value : Str, rest : HttpHeaderState }, [BadHeader, MissingHeader(Str)])
		parse_u64 : HttpHeaderEncoding, HttpHeaderState -> Try({ value : U64, rest : HttpHeaderState }, [BadHeader, MissingHeader(Str)])
		parse_record_start : HttpHeaderEncoding, HttpHeaderState -> Try([Counted({ len : U64, rest : HttpHeaderState }), Uncounted(HttpHeaderState)], [BadHeader, MissingHeader(Str)])
		parse_record_field : HttpHeaderEncoding, FieldName.FieldNames(_shape), HttpHeaderState -> Try( [ Field({ field : FieldName(_shape), rest : HttpHeaderState }), TryField({ name : Str, rest : HttpHeaderState }), TryFieldCaseless({ name : Str, rest : HttpHeaderState }), Continue(HttpHeaderState), Done(HttpHeaderState), ], [BadHeader, MissingHeader(Str)], )
		parse_record_after_field : HttpHeaderEncoding, HttpHeaderState -> Try([Continue(HttpHeaderState), Done(HttpHeaderState)], [BadHeader, MissingHeader(Str)])
		skip_record_field : HttpHeaderEncoding, HttpHeaderState -> Try(HttpHeaderState, [BadHeader, MissingHeader(Str)])
	}
	HttpHeader :: {}.{
		parser_for : () -> (Str -> Try(output, [BadHeader, MissingHeader(Str)])) where [output.Parseable([BadHeader, MissingHeader(Str)])]
		parse : Str -> Try(output, [BadHeader, MissingHeader(Str)]) where [output.Parseable([BadHeader, MissingHeader(Str)])]
		parse_str : HttpHeaderEncoding, HttpHeaderState -> Try({ value : Str, rest : HttpHeaderState }, [BadHeader, MissingHeader(Str)])
		parse_u64 : HttpHeaderEncoding, HttpHeaderState -> Try({ value : U64, rest : HttpHeaderState }, [BadHeader, MissingHeader(Str)])
		parse_record_field_from_headers : FieldName.FieldNames(_shape), Str -> Try( [ Field({ field : FieldName(_shape), rest : HttpHeaderState }), TryField({ name : Str, rest : HttpHeaderState }), TryFieldCaseless({ name : Str, rest : HttpHeaderState }), Continue(HttpHeaderState), Done(HttpHeaderState), ], [BadHeader], )
		take_header_value : Str -> Try({ value : Str, after : Str }, [BadHeader])
		underscores_to_dashes : Str -> Str
	}
}
Str :: [ProvidedByCompiler].{
	parser_for : _
	encoder_for : _
	Utf8Problem : StrUtf8Problem
	Utf16Problem : StrUtf16Problem
	Utf32Problem : StrUtf32Problem
	len : Str -> [LearnAboutStringsInRoc(Str)]
	is_empty : Str -> Bool
	concat : Str, Str -> Str
	contains : Str, Str -> Bool
	trim : Str -> Str
	trim_start : Str -> Str
	trim_end : Str -> Str
	caseless_ascii_equals : Str, Str -> Bool
	with_ascii_lowercased : Str -> Str
	with_ascii_uppercased : Str -> Str
	starts_with : Str, Str -> Bool
	ends_with : Str, Str -> Bool
	repeat : Str, U64 -> Str
	with_prefix : Str, Str -> Str
	drop_prefix : Str, Str -> Str
	drop_prefix_caseless_ascii : Str, Str -> Try(Str, [NotFound])
	drop_suffix : Str, Str -> Str
	split_first : Str, Str -> Try({ before : Str, after : Str }, [NotFound])
	split_last : Str, Str -> Try({ before : Str, after : Str }, [NotFound])
	replace_each : Str, Str, Str -> Str
	replace_first : Str, Str, Str -> Str
	replace_last : Str, Str, Str -> Str
	count_utf8_bytes : Str -> U64
	iter_utf8 : Str -> Iter(U8)
	drop_first_bytes : Str, U64 -> Try(Str, [BadUtf8])
	drop_last_bytes : Str, U64 -> Try(Str, [BadUtf8])
	with_capacity : U64 -> Str
	reserve : Str, U64 -> Str
	release_excess_capacity : Str -> Str
	to_utf8 : Str -> List(U8)
	to_str : Str -> Str
	from_utf8_lossy : List(U8) -> Str
	from_utf8 : List(U8) -> Try(Str, [BadUtf8({ problem : Str.Utf8Problem, index : U64 })])
	from_utf16_le : List(U8) -> Try(Str, [BadUtf16({ problem : Str.Utf16Problem, index : U64 })])
	from_utf16_le_lossy : List(U8) -> Str
	from_utf16_be : List(U8) -> Try(Str, [BadUtf16({ problem : Str.Utf16Problem, index : U64 })])
	from_utf16_be_lossy : List(U8) -> Str
	from_utf16_bom : List(U8) -> Try(Str, [BadUtf16({ problem : Str.Utf16Problem, index : U64 }), MissingByteOrderMark])
	from_utf16_bom_lossy : List(U8) -> Try(Str, [MissingByteOrderMark])
	from_utf32_le : List(U8) -> Try(Str, [BadUtf32({ problem : Str.Utf32Problem, index : U64 })])
	from_utf32_le_lossy : List(U8) -> Str
	from_utf32_be : List(U8) -> Try(Str, [BadUtf32({ problem : Str.Utf32Problem, index : U64 })])
	from_utf32_be_lossy : List(U8) -> Str
	from_utf32_bom : List(U8) -> Try(Str, [BadUtf32({ problem : Str.Utf32Problem, index : U64 }), MissingByteOrderMark])
	from_utf32_bom_lossy : List(U8) -> Try(Str, [MissingByteOrderMark])
	from_quote : Str -> Try(Str, [BadQuotedBytes(Str)])
	from_interpolation : List(Str) -> Try((Iter(Str) -> Str), [InvalidInterpolation(Str)])
	split_on : Str, Str -> List(Str)
	join_with : List(Str), Str -> Str
	is_eq : Str, Str -> Bool
	to_hash : Str, Hasher -> Hasher
	inspect : _val -> Str
	encode : Str, fmt -> Try(encoded, err) where [fmt.encode_str : fmt, Str -> Try(encoded, err)]
	decode : src, fmt -> (Try(Str, err), src) where [fmt.decode_str : fmt, src -> (Try(Str, err), src)]
}
Hasher :: { state : U64 }.{
	write_bool : Hasher, Bool -> Hasher
	write_u8 : Hasher, U8 -> Hasher
	write_u16 : Hasher, U16 -> Hasher
	write_u32 : Hasher, U32 -> Hasher
	write_u64 : Hasher, U64 -> Hasher
	write_u128 : Hasher, U128 -> Hasher
	write_i8 : Hasher, I8 -> Hasher
	write_i16 : Hasher, I16 -> Hasher
	write_i32 : Hasher, I32 -> Hasher
	write_i64 : Hasher, I64 -> Hasher
	write_i128 : Hasher, I128 -> Hasher
	write_f32 : Hasher, F32 -> Hasher
	write_f64 : Hasher, F64 -> Hasher
	write_dec : Hasher, Dec -> Hasher
	write_bytes : Hasher, List(U8) -> Hasher
	write_str : Hasher, Str -> Hasher
}
Crypto :: {}.{
	DigestBytesErr := [WrongLength({ expected : U64, actual : U64 })].{
	}
	DigestHexErr := [ WrongLength({ expected : U64, actual : U64 }), InvalidHex({ index : U64, byte : U8 }), ].{
	}
	SHA256 :: {}.{
		Digest :: { bytes : List(U8) }.{
			to_bytes : Digest -> List(U8)
			to_hex : Digest -> Str
			from_bytes : List(U8) -> Try(Digest, Crypto.DigestBytesErr)
			from_hex : Str -> Try(Digest, Crypto.DigestHexErr)
			is_eq : Digest, Digest -> Bool
			to_hash : Digest, Builtin.Hasher -> Builtin.Hasher
			to_inspect : Digest -> Str
		}
		Hasher :: { state : List(U8) }.{
			empty : () -> Hasher
			write : Hasher, List(U8) -> Hasher
			finish : Hasher -> Digest
		}
		hash : List(U8) -> Digest
		hash_chunks : Iter(List(U8)) -> Digest
	}
	BLAKE3 :: {}.{
		Digest :: { bytes : List(U8) }.{
			to_bytes : Digest -> List(U8)
			to_hex : Digest -> Str
			from_bytes : List(U8) -> Try(Digest, Crypto.DigestBytesErr)
			from_hex : Str -> Try(Digest, Crypto.DigestHexErr)
			is_eq : Digest, Digest -> Bool
			to_hash : Digest, Builtin.Hasher -> Builtin.Hasher
			to_inspect : Digest -> Str
		}
		Hasher :: { state : List(U8) }.{
			empty : () -> Hasher
			write : Hasher, List(U8) -> Hasher
			finish : Hasher -> Digest
		}
		hash : List(U8) -> Digest
		hash_chunks : Iter(List(U8)) -> Digest
	}
}
Iter(item) :: { len_if_known : Try(U64, [Unknown]), step : () -> [One({ item : item, rest : Iter(item) }), Skip({ rest : Iter(item) }), Done], }.{
	custom : state, Try(U64, [Unknown]), (state -> Try((item, state), [NoMore])) -> Iter(item)
	iter : Iter(item) -> Iter(item)
	empty : () -> Iter(item)
	single : item -> Iter(item)
	prepended : Iter(item), item -> Iter(item)
	concat : Iter(item), Iter(item) -> Iter(item)
	append : Iter(item), item -> Iter(item)
	next : Iter(item) -> [One({ item : item, rest : Iter(item) }), Skip({ rest : Iter(item) }), Done]
	first : Iter(item) -> Try(item, [IterWasEmpty])
	map : Iter(a), (a -> b) -> Iter(b)
	join_map : Iter(a), (a -> Iter(b)) -> Iter(b)
	with_index : Iter(a) -> Iter((U64, a))
	keep_if : Iter(a), (a -> Bool) -> Iter(a)
	drop_if : Iter(a), (a -> Bool) -> Iter(a)
	keep_oks : Iter(before), (before -> Try(after, _err)) -> Iter(after)
	keep_errs : Iter(before), (before -> Try(_ok, after)) -> Iter(after)
	fold : Iter(a), acc, (acc, a -> acc) -> acc
	sum : Iter(item) -> item where [item.plus : item, item -> item, item.default : () -> item]
	product : Iter(item) -> Try(item, [IterWasEmpty]) where [item.times : item, item -> item]
	min : Iter(item) -> Try(item, [IterWasEmpty]) where [item.min : item, item -> item]
	max : Iter(item) -> Try(item, [IterWasEmpty]) where [item.max : item, item -> item]
	len_if_known : Iter(item) -> Try(U64, [Unknown])
	collect : Iter(item) -> output where [output.from_iter : Iter(item) -> output]
	stream : Iter(item) -> Stream(item)
	take_first : Iter(item), U64 -> Iter(item)
	drop_first : Iter(item), U64 -> Iter(item)
	step_by : Iter(item), U64 -> Iter(item)
}
Stream(item) :: { len_if_known : Try(U64, [Unknown]), step! : () => [One({ item : item, rest : Stream(item) }), Skip({ rest : Stream(item) }), Done], }.{
	from_iter : Iter(item) -> Stream(item)
	custom : state, Try(U64, [Unknown]), (state => Try((item, state), [NoMore])) -> Stream(item)
	map : Stream(a), (a => b) -> Stream(b)
	map! : Stream(a), (a => b) => Stream(b)
	with_index : Stream(a) -> Stream((U64, a))
	keep_if : Stream(a), (a => Bool) -> Stream(a)
	drop_if : Stream(a), (a => Bool) -> Stream(a)
	take_first : Stream(item), U64 -> Stream(item)
	drop_first : Stream(item), U64 -> Stream(item)
	stream : Stream(item) -> Stream(item)
	fold! : Stream(a), acc, (acc, a => acc) => acc
	for_each! : Stream(a), (a => {}) => {}
	next! : Stream(item) => [One({ item : item, rest : Stream(item) }), Skip({ rest : Stream(item) }), Done]
	len_if_known : Stream(item) -> Try(U64, [Unknown])
	collect! : Stream(item) => List(item)
}
List(_item) :: [ProvidedByCompiler].{
	parser_for : _
	len : List(_item) -> U64
	capacity : List(_item) -> U64
	is_empty : List(_item) -> Bool
	iter : List(item) -> Iter(item)
	iter_rev : List(item) -> Iter(item)
	cycle : List(item) -> Iter(item)
	from_iter : Iter(item) -> List(item)
	concat : List(item), List(item) -> List(item)
	join : List(List(item)) -> List(item)
	join_map : List(a), (a -> List(b)) -> List(b)
	intersperse : List(a), a -> List(a)
	with_capacity : U64 -> List(item)
	reserve : List(item), U64 -> List(item)
	release_excess_capacity : List(item) -> List(item)
	sort : List(item) -> List(item) where [item.Sort]
	sort_by : List(item), (item -> field) -> List(item) where [field.Sort]
	sort_with : List(item), (item, item -> [Before, Same, After]) -> List(item)
	sort_reversed : List(item) -> List(item) where [item.Sort]
	sort_by_reversed : List(item), (item -> field) -> List(item) where [field.Sort]
	sort_with_reversed : List(item), (item, item -> [Before, Same, After]) -> List(item)
	is_eq : List(item), List(item) -> Bool where [item.is_eq : item, item -> Bool]
	to_hash : List(item), Hasher -> Hasher where [item.to_hash : item, Hasher -> Hasher]
	append : List(a), a -> List(a)
	append_if_ok : List(a), Try(a, err) -> List(a)
	append_range_within : List(a), U64, U64 -> Try(List(a), [OutOfBounds])
	copy_range_within : List(a), U64, U64, U64 -> Try(List(a), [OutOfBounds])
	append_sublist : List(a), List(a), { start : U64, len : U64 } -> List(a)
	prepend_if_ok : List(a), Try(a, err) -> List(a)
	prepend : List(a), a -> List(a)
	first : List(item) -> Try(item, [ListWasEmpty])
	get : List(item), U64 -> Try(item, [OutOfBounds])
	prefetched : List(item), U64 -> List(item)
	subscript : List(item), U64 -> Try(item, [OutOfBounds])
	get_wrap : List(item), U64 -> Try(item, [ListWasEmpty])
	set : List(a), U64, a -> Try(List(a), [OutOfBounds])
	replace : List(a), U64, a -> Try({ list : List(a), prev : a }, [OutOfBounds])
	update : List(a), U64, (a -> a) -> Try(List(a), [OutOfBounds])
	swap : List(a), U64, U64 -> Try(List(a), [OutOfBounds])
	insert : List(a), U64, a -> Try(List(a), [OutOfBounds])
	rev : List(item) -> List(item)
	for_each! : List(item), (item => {}) => {}
	map : List(a), (a -> b) -> List(b)
	map_with_index : List(a), (a, U64 -> b) -> List(b)
	map2 : List(a), List(b), (a, b -> c) -> List(c)
	map3 : List(a), List(b), List(c), (a, b, c -> d) -> List(d)
	map4 : List(a), List(b), List(c), List(d), (a, b, c, d -> e) -> List(e)
	keep_if : List(a), (a -> Bool) -> List(a)
	drop_if : List(a), (a -> Bool) -> List(a)
	keep_until : List(item), (item -> Bool) -> List(item)
	keep_while : List(item), (item -> Bool) -> List(item)
	keep_oks : List(before), (before -> Try(after, _err)) -> List(after)
	keep_errs : List(before), (before -> Try(_ok, after)) -> List(after)
	count_if : List(a), (a -> Bool) -> U64
	tally : List(a) -> Dict(a, U64) where [a.is_eq : a, a -> Bool, a.to_hash : a, Hasher -> Hasher]
	map_try : List(a), (a -> Try(b, err)) -> Try(List(b), err)
	map_try! : List(a), (a => Try(b, err)) => Try(List(b), err)
	keep_if_try : List(a), (a -> Try(Bool, err)) -> Try(List(a), err)
	keep_if_try! : List(a), (a => Try(Bool, err)) => Try(List(a), err)
	fold_try : List(item), state, (state, item -> Try(state, err)) -> Try(state, err)
	fold_try! : List(item), state, (state, item => Try(state, err)) => Try(state, err)
	fold : List(item), state, (state, item -> state) -> state
	fold_with_index : List(item), state, (state, item, U64 -> state) -> state
	fold_until : List(item), state, (state, item -> [Continue(state), Break(state)]) -> state
	fold_with_index_until : List(item), state, (state, item, U64 -> [Continue(state), Break(state)]) -> state
	fold_rev : List(item), state, (item, state -> state) -> state
	starts_with : List(a), List(a) -> Bool where [a.is_eq : a, a -> Bool]
	ends_with : List(a), List(a) -> Bool where [a.is_eq : a, a -> Bool]
	any : List(a), (a -> Bool) -> Bool
	contains : List(a), a -> Bool where [a.is_eq : a, a -> Bool]
	all : List(a), (a -> Bool) -> Bool
	last : List(item) -> Try(item, [ListWasEmpty])
	single : item -> List(item)
	drop_at : List(a), U64 -> List(a)
	drop_swap : List(a), U64 -> List(a)
	sublist : List(a), { start : U64, len : U64 } -> List(a)
	chunks_of : List(a), U64 -> List(List(a))
	take_first : List(a), U64 -> List(a)
	clear : List(a) -> List(a)
	take_last : List(a), U64 -> List(a)
	drop_first : List(a), U64 -> List(a)
	drop_last : List(a), U64 -> List(a)
	find_first : List(a), (a -> Bool) -> Try(a, [NotFound])
	find_last : List(a), (a -> Bool) -> Try(a, [NotFound])
	find_first_index : List(a), (a -> Bool) -> Try(U64, [NotFound])
	find_last_index : List(a), (a -> Bool) -> Try(U64, [NotFound])
	split_at : List(a), U64 -> { before : List(a), others : List(a) }
	split_on : List(a), a -> List(List(a)) where [a.is_eq : a, a -> Bool]
	split_if : List(a), (a -> Bool) -> List(List(a))
	split_on_list : List(a), List(a) -> List(List(a)) where [a.is_eq : a, a -> Bool]
	split_first : List(a), a -> Try({ before : List(a), after : List(a) }, [NotFound]) where [a.is_eq : a, a -> Bool]
	split_last : List(a), a -> Try({ before : List(a), after : List(a) }, [NotFound]) where [a.is_eq : a, a -> Bool]
	repeat : a, U64 -> List(a)
	sum : List(item) -> item where [item.plus : item, item -> item, item.default : () -> item]
	min : List(a) -> Try(a, [ListWasEmpty]) where [a.min : a, a -> a]
	max : List(a) -> Try(a, [ListWasEmpty]) where [a.max : a, a -> a]
	encoder_for : encoding -> (List(item), state -> Try(state, err)) where [ item.encoder_for : encoding -> (item, state -> Try(state, err)), encoding.encode_list : state, U64, (container_state, (container_state, (state -> Try(state, err)) -> Try(container_state, err)) -> Try(container_state, err)) -> Try(state, err), ]
	decode : src, fmt -> (Try(List(item), err), src) where [ fmt.decode_list : fmt, src, (src, fmt -> (Try(item, err), src)) -> (Try(List(item), err), src), item.decode : src, fmt -> (Try(item, err), src), ]
}
Bool := [False, True].{
	parser_for : _
	encoder_for : _
	not : Bool -> Bool
	is_eq : Bool, Bool -> Bool
	to_hash : Bool, Hasher -> Hasher
	encode : Bool, fmt -> Try(encoded, err) where [fmt.encode_bool : fmt, Bool -> Try(encoded, err)]
	decode : src, fmt -> (Try(Bool, err), src) where [fmt.decode_bool : fmt, src -> (Try(Bool, err), src)]
}
Box(item) :: [ProvidedByCompiler(item)].{
	parser_for : _
	encoder_for : _
	box : item -> Box(item)
	unbox : Box(item) -> item
}
Try(ok, err) := [Ok(ok), Err(err)].{
	parser_for : _
	encoder_for : _
	is_ok : Try(_ok, _err) -> Bool
	is_err : Try(_ok, _err) -> Bool
	ok_or : Try(ok, _err), ok -> ok
	err_or : Try(_ok, err), err -> err
	map_ok : Try(a, err), (a -> b) -> Try(b, err)
	map_ok! : Try(a, err), (a => b) => Try(b, err)
	map_err : Try(ok, a), (a -> b) -> Try(ok, b)
	map_err! : Try(ok, a), (a => b) => Try(ok, b)
	map_both : Try(a, b), (a -> c), (b -> d) -> Try(c, d)
	map_both! : Try(a, b), (a => c), (b => d) => Try(c, d)
	map2 : Try(a, err), Try(b, err), (a, b -> c) -> Try(c, err)
	map2! : Try(a, err), Try(b, err), (a, b => c) => Try(c, err)
	join_map : Try(a, err), (a -> Try(b, err)) -> Try(b, err)
	join_map! : Try(a, err), (a => Try(b, err)) => Try(b, err)
	join : Try(Try(a, err), err) -> Try(a, err)
	on_err : Try(ok, a), (a -> Try(ok, b)) -> Try(ok, b)
	on_err! : Try(ok, a), (a => Try(ok, b)) => Try(ok, b)
	catch : Try(ok, err), (err -> a), (ok -> a) -> a
	catch! : Try(ok, err), (err => a), (ok => a) => a
	collapse : Try(a, a) -> a
	is_eq : Try(ok, err), Try(ok, err) -> Bool where [ ok.is_eq : ok, ok -> Bool, err.is_eq : err, err -> Bool, ]
	to_hash : Try(ok, err), Hasher -> Hasher where [ ok.to_hash : ok, Hasher -> Hasher, err.to_hash : err, Hasher -> Hasher, ]
}
Dict(k, v) :: [ HashMap({ entries : List((k, v)), buckets : List({ dist_and_fingerprint : U32, entry_index : U32 }), max_entries_before_grow : U64, shifts : U8 }), ].{
	parser_for : _
	encoder_for : _
	DictBucket : { dist_and_fingerprint : U32, entry_index : U32 }
	DictData(k, v) : { entries : List((k, v)), buckets : List(DictBucket), max_entries_before_grow : U64, shifts : U8, }
	DictMetadata : { buckets : List(DictBucket), max_entries_before_grow : U64, shifts : U8, }
	is_eq : Dict(k, v), Dict(k, v) -> Bool where [ k.is_eq : k, k -> Bool, k.to_hash : k, Hasher -> Hasher, v.is_eq : v, v -> Bool, ]
	to_hash : Dict(k, v), Hasher -> Hasher where [ k.to_hash : k, Hasher -> Hasher, v.to_hash : v, Hasher -> Hasher, ]
	to_inspect : Dict(k, v) -> Str
	empty : () -> Dict(_k, _v)
	with_capacity : U64 -> Dict(_k, _v)
	capacity : Dict(_k, _v) -> U64
	reserve : Dict(k, v), U64 -> Dict(k, v) where [k.to_hash : k, Hasher -> Hasher]
	release_excess_capacity : Dict(k, v) -> Dict(k, v) where [k.to_hash : k, Hasher -> Hasher]
	clear : Dict(k, v) -> Dict(k, v)
	single : k, v -> Dict(k, v) where [k.is_eq : k, k -> Bool, k.to_hash : k, Hasher -> Hasher]
	len : Dict(_k, _v) -> U64
	is_empty : Dict(_k, _v) -> Bool
	get : Dict(k, v), k -> Try(v, [KeyNotFound]) where [k.is_eq : k, k -> Bool, k.to_hash : k, Hasher -> Hasher]
	subscript : Dict(k, v), k -> Try(v, [KeyNotFound]) where [k.is_eq : k, k -> Bool, k.to_hash : k, Hasher -> Hasher]
	contains : Dict(k, _v), k -> Bool where [k.is_eq : k, k -> Bool, k.to_hash : k, Hasher -> Hasher]
	insert : Dict(k, v), k, v -> Dict(k, v) where [k.is_eq : k, k -> Bool, k.to_hash : k, Hasher -> Hasher]
	remove : Dict(k, v), k -> Dict(k, v) where [k.is_eq : k, k -> Bool, k.to_hash : k, Hasher -> Hasher]
	to_list : Dict(k, v) -> List((k, v))
	iter : Dict(k, v) -> Iter((k, v))
	iter_rev : Dict(k, v) -> Iter((k, v))
	from_list : List((k, v)) -> Dict(k, v) where [k.is_eq : k, k -> Bool, k.to_hash : k, Hasher -> Hasher]
	from_iter : Iter((k, v)) -> Dict(k, v) where [k.is_eq : k, k -> Bool, k.to_hash : k, Hasher -> Hasher]
	keys : Dict(k, _v) -> List(k)
	values : Dict(_k, v) -> List(v)
	fold : Dict(k, v), state, (state, k, v -> state) -> state
	fold_until : Dict(k, v), state, (state, k, v -> [Continue(state), Break(state)]) -> state
	keep_if : Dict(k, v), ((k, v) -> Bool) -> Dict(k, v) where [k.to_hash : k, Hasher -> Hasher]
	drop_if : Dict(k, v), ((k, v) -> Bool) -> Dict(k, v) where [k.to_hash : k, Hasher -> Hasher]
	map : Dict(k, a), (k, a -> b) -> Dict(k, b)
	join_map : Dict(a, b), (a, b -> Dict(x, y)) -> Dict(x, y) where [x.is_eq : x, x -> Bool, x.to_hash : x, Hasher -> Hasher]
	insert_all : Dict(k, v), Dict(k, v) -> Dict(k, v) where [k.is_eq : k, k -> Bool, k.to_hash : k, Hasher -> Hasher]
	keep_shared : Dict(k, v), Dict(k, v) -> Dict(k, v) where [ k.is_eq : k, k -> Bool, k.to_hash : k, Hasher -> Hasher, v.is_eq : v, v -> Bool, ]
	remove_all : Dict(k, v), Dict(k, _w) -> Dict(k, v) where [k.is_eq : k, k -> Bool, k.to_hash : k, Hasher -> Hasher]
	update : Dict(k, v), k, (Try(v, [Missing]) -> Try(v, [Missing])) -> Dict(k, v) where [k.is_eq : k, k -> Bool, k.to_hash : k, Hasher -> Hasher]
}
Set(item) :: Dict(item, {}).{
	parser_for : _
	encoder_for : _
	is_eq : Set(a), Set(a) -> Bool where [a.is_eq : a, a -> Bool, a.to_hash : a, Hasher -> Hasher]
	to_hash : Set(a), Hasher -> Hasher where [a.to_hash : a, Hasher -> Hasher]
	to_inspect : Set(a) -> Str
	empty : () -> Set(_item)
	single : item -> Set(item) where [item.is_eq : item, item -> Bool, item.to_hash : item, Hasher -> Hasher]
	len : Set(_item) -> U64
	is_empty : Set(_item) -> Bool
	contains : Set(a), a -> Bool where [a.is_eq : a, a -> Bool, a.to_hash : a, Hasher -> Hasher]
	insert : Set(a), a -> Set(a) where [a.is_eq : a, a -> Bool, a.to_hash : a, Hasher -> Hasher]
	remove : Set(a), a -> Set(a) where [a.is_eq : a, a -> Bool, a.to_hash : a, Hasher -> Hasher]
	to_list : Set(a) -> List(a)
	fold : Set(a), state, (state, a -> state) -> state
	iter : Set(a) -> Iter(a)
	iter_rev : Set(a) -> Iter(a)
	from_list : List(a) -> Set(a) where [a.is_eq : a, a -> Bool, a.to_hash : a, Hasher -> Hasher]
	keep_if : Set(a), (a -> Bool) -> Set(a) where [a.to_hash : a, Hasher -> Hasher]
	drop_if : Set(a), (a -> Bool) -> Set(a) where [a.to_hash : a, Hasher -> Hasher]
	union : Set(a), Set(a) -> Set(a) where [a.is_eq : a, a -> Bool, a.to_hash : a, Hasher -> Hasher]
	intersection : Set(a), Set(a) -> Set(a) where [a.is_eq : a, a -> Bool, a.to_hash : a, Hasher -> Hasher]
	difference : Set(a), Set(a) -> Set(a) where [a.is_eq : a, a -> Bool, a.to_hash : a, Hasher -> Hasher]
	map : Set(a), (a -> b) -> Set(b) where [b.is_eq : b, b -> Bool, b.to_hash : b, Hasher -> Hasher]
	with_capacity : U64 -> Set(_item)
	capacity : Set(_item) -> U64
	reserve : Set(item), U64 -> Set(item) where [item.to_hash : item, Hasher -> Hasher]
	release_excess_capacity : Set(item) -> Set(item) where [item.to_hash : item, Hasher -> Hasher]
	clear : Set(item) -> Set(item)
	subscript : Set(item), item -> Bool where [item.is_eq : item, item -> Bool, item.to_hash : item, Hasher -> Hasher]
	from_iter : Iter(item) -> Set(item) where [item.is_eq : item, item -> Bool, item.to_hash : item, Hasher -> Hasher]
	fold_until : Set(item), state, (state, item -> [Continue(state), Break(state)]) -> state
	join_map : Set(a), (a -> Set(b)) -> Set(b) where [b.is_eq : b, b -> Bool, b.to_hash : b, Hasher -> Hasher]
}
Num :: {}.{
	RawOrder := [After, Before, Same]
	Range(num) :: { lower : num, upper : num, step : num, upper_bound : [Exclusive, Inclusive], direction : [To, From], len_if_known : Try(U64, [Unknown]), }.{
		custom : { lower : num, upper : num, step : num, upper_bound : [Exclusive, Inclusive], direction : [To, From], len_if_known : Try(U64, [Unknown]), } -> Range(num)
		len_if_known : Range(num) -> Try(U64, [Unknown])
		step_by : Range(num), num -> Range(num) where [num.range_len_if_known : num, num, num, [Exclusive, Inclusive] -> Try(U64, [Unknown])]
		iter : Range(num) -> Iter(num) where [num.range_iter : num, num, num, [Exclusive, Inclusive], [To, From], Try(U64, [Unknown]) -> Iter(num)]
		iter_rev : Range(num) -> Iter(num) where [ num.range_exclusive_to : num, num -> Range(num), num.range_inclusive_to : num, num -> Range(num), num.range_exclusive_from : num, num -> Range(num), num.range_inclusive_from : num, num -> Range(num), num.range_len_if_known : num, num, num, [Exclusive, Inclusive] -> Try(U64, [Unknown]), num.range_iter : num, num, num, [Exclusive, Inclusive], [To, From], Try(U64, [Unknown]) -> Iter(num), ]
	}
	Numeral :: [ Literal( { is_negative : Bool, digits_before_pt : List(U8), digits_after_pt : List(U8), digits_after_pt_count : U64, }, ), ].{
		is_negative : Numeral -> Bool
		digits_before_pt : Numeral -> List(U8)
		digits_after_pt : Numeral -> List(U8)
		digits_after_pt_count : Numeral -> U64
	}
	U8 :: [ProvidedByCompiler].{
		parser_for : _
		encoder_for : _
		default : () -> U8
		highest : U8
		lowest : U8
		to_str : U8 -> Str
		is_zero : U8 -> Bool
		is_eq : U8, U8 -> Bool
		to_hash : U8, Hasher -> Hasher
		is_gt : U8, U8 -> Bool
		is_gte : U8, U8 -> Bool
		is_lt : U8, U8 -> Bool
		is_lte : U8, U8 -> Bool
		order_relative_to : U8, U8 -> [Before, Same, After]
		is_even : U8 -> Bool
		is_odd : U8 -> Bool
		is_multiple_of : U8, U8 -> Bool
		max : U8, U8 -> U8
		min : U8, U8 -> U8
		plus : U8, U8 -> U8
		plus_wrap : U8, U8 -> U8
		plus_overflows : U8, U8 -> Bool
		plus_try : U8, U8 -> Try(U8, [Overflow])
		range_len_if_known : U8, U8, U8, [Exclusive, Inclusive] -> Try(U64, [Unknown])
		range_iter : U8, U8, U8, [Exclusive, Inclusive], [To, From], Try(U64, [Unknown]) -> Iter(U8)
		range_exclusive_to : U8, U8 -> Range(U8)
		range_inclusive_to : U8, U8 -> Range(U8)
		range_exclusive_from : U8, U8 -> Range(U8)
		range_inclusive_from : U8, U8 -> Range(U8)
		plus_saturated : U8, U8 -> U8
		minus : U8, U8 -> U8
		minus_wrap : U8, U8 -> U8
		minus_overflows : U8, U8 -> Bool
		minus_try : U8, U8 -> Try(U8, [Overflow])
		minus_saturated : U8, U8 -> U8
		times : U8, U8 -> U8
		times_wrap : U8, U8 -> U8
		times_overflows : U8, U8 -> Bool
		times_try : U8, U8 -> Try(U8, [Overflow])
		times_saturated : U8, U8 -> U8
		pow : U8, U8 -> U8
		pow_try : U8, U8 -> Try(U8, [Overflow])
		div_by : U8, U8 -> U8
		div_try : U8, U8 -> Try(U8, [DivByZero])
		div_ceil_by : U8, U8 -> U8
		div_ceil_try : U8, U8 -> Try(U8, [DivByZero])
		div_floor_by : U8, U8 -> U8
		div_trunc_by : U8, U8 -> U8
		rem_by : U8, U8 -> U8
		mod_by : U8, U8 -> U8
		abs_diff : U8, U8 -> U8
		shl_wrap : U8, U8 -> U8
		shr_wrap : U8, U8 -> U8
		shr_zf_wrap : U8, U8 -> U8
		bitwise_and : U8, U8 -> U8
		bitwise_or : U8, U8 -> U8
		bitwise_xor : U8, U8 -> U8
		bitwise_not : U8 -> U8
		count_leading_zero_bits : U8 -> U8
		count_trailing_zero_bits : U8 -> U8
		count_one_bits : U8 -> U8
		from_int_digits : List(U8) -> Try(U8, [OutOfRange])
		from_numeral : Numeral -> Try(U8, [InvalidNumeral(Str)])
		from_str : Str -> Try(U8, [BadNumStr])
		from_str_prefix : Str -> Try({ value : U8, rest : Str }, [OutOfRange, NotANumber])
		from_utf8_prefix : List(U8) -> Try({ value : U8, rest : List(U8) }, [OutOfRange, NotANumber])
		to : U8, U8 -> Iter(U8)
		until : U8, U8 -> Iter(U8)
		to_i8_wrap : U8 -> I8
		to_i8_try : U8 -> Try(I8, [OutOfRange])
		to_i16 : U8 -> I16
		to_i32 : U8 -> I32
		to_i64 : U8 -> I64
		to_i128 : U8 -> I128
		to_u8 : U8 -> U8
		to_u8_try : U8 -> Try(U8, _never_fails)
		to_u8_wrap : U8 -> U8
		to_u16 : U8 -> U16
		to_u32 : U8 -> U32
		to_u64 : U8 -> U64
		to_u128 : U8 -> U128
		to_f32 : U8 -> F32
		to_f64 : U8 -> F64
		to_dec : U8 -> Dec
		encode : U8, fmt -> Try(encoded, err) where [fmt.encode_u8 : fmt, U8 -> Try(encoded, err)]
		decode : src, fmt -> (Try(U8, err), src) where [fmt.decode_u8 : fmt, src -> (Try(U8, err), src)]
	}
	I8 :: [ProvidedByCompiler].{
		parser_for : _
		encoder_for : _
		default : () -> I8
		highest : I8
		lowest : I8
		to_str : I8 -> Str
		is_zero : I8 -> Bool
		is_negative : I8 -> Bool
		is_positive : I8 -> Bool
		is_eq : I8, I8 -> Bool
		to_hash : I8, Hasher -> Hasher
		is_gt : I8, I8 -> Bool
		is_gte : I8, I8 -> Bool
		is_lt : I8, I8 -> Bool
		is_lte : I8, I8 -> Bool
		order_relative_to : I8, I8 -> [Before, Same, After]
		is_even : I8 -> Bool
		is_odd : I8 -> Bool
		is_multiple_of : I8, I8 -> Bool
		max : I8, I8 -> I8
		min : I8, I8 -> I8
		negate : I8 -> I8
		abs : I8 -> I8
		plus : I8, I8 -> I8
		plus_wrap : I8, I8 -> I8
		plus_overflows : I8, I8 -> Bool
		plus_try : I8, I8 -> Try(I8, [Overflow])
		range_len_if_known : I8, I8, I8, [Exclusive, Inclusive] -> Try(U64, [Unknown])
		range_iter : I8, I8, I8, [Exclusive, Inclusive], [To, From], Try(U64, [Unknown]) -> Iter(I8)
		range_exclusive_to : I8, I8 -> Range(I8)
		range_inclusive_to : I8, I8 -> Range(I8)
		range_exclusive_from : I8, I8 -> Range(I8)
		range_inclusive_from : I8, I8 -> Range(I8)
		plus_saturated : I8, I8 -> I8
		minus : I8, I8 -> I8
		minus_wrap : I8, I8 -> I8
		minus_overflows : I8, I8 -> Bool
		minus_try : I8, I8 -> Try(I8, [Overflow])
		minus_saturated : I8, I8 -> I8
		times : I8, I8 -> I8
		times_wrap : I8, I8 -> I8
		times_overflows : I8, I8 -> Bool
		times_try : I8, I8 -> Try(I8, [Overflow])
		times_saturated : I8, I8 -> I8
		pow : I8, I8 -> I8
		pow_try : I8, I8 -> Try(I8, [Overflow, Underflow])
		div_by : I8, I8 -> I8
		div_try : I8, I8 -> Try(I8, [DivByZero, Overflow])
		div_ceil_by : I8, I8 -> I8
		div_ceil_try : I8, I8 -> Try(I8, [DivByZero, Overflow])
		div_floor_by : I8, I8 -> I8
		div_trunc_by : I8, I8 -> I8
		rem_by : I8, I8 -> I8
		mod_by : I8, I8 -> I8
		abs_diff : I8, I8 -> U8
		shl_wrap : I8, U8 -> I8
		shr_wrap : I8, U8 -> I8
		shr_zf_wrap : I8, U8 -> I8
		bitwise_and : I8, I8 -> I8
		bitwise_or : I8, I8 -> I8
		bitwise_xor : I8, I8 -> I8
		bitwise_not : I8 -> I8
		count_leading_zero_bits : I8 -> U8
		count_trailing_zero_bits : I8 -> U8
		count_one_bits : I8 -> U8
		to : I8, I8 -> Iter(I8)
		until : I8, I8 -> Iter(I8)
		from_int_digits : List(U8) -> Try(I8, [OutOfRange])
		from_numeral : Numeral -> Try(I8, [InvalidNumeral(Str)])
		from_str : Str -> Try(I8, [BadNumStr])
		from_str_prefix : Str -> Try({ value : I8, rest : Str }, [OutOfRange, NotANumber])
		from_utf8_prefix : List(U8) -> Try({ value : I8, rest : List(U8) }, [OutOfRange, NotANumber])
		to_i8 : I8 -> I8
		to_i8_try : I8 -> Try(I8, _never_fails)
		to_i8_wrap : I8 -> I8
		to_i16 : I8 -> I16
		to_i32 : I8 -> I32
		to_i64 : I8 -> I64
		to_i128 : I8 -> I128
		to_u8_wrap : I8 -> U8
		to_u8_try : I8 -> Try(U8, [OutOfRange])
		to_u16_wrap : I8 -> U16
		to_u16_try : I8 -> Try(U16, [OutOfRange])
		to_u32_wrap : I8 -> U32
		to_u32_try : I8 -> Try(U32, [OutOfRange])
		to_u64_wrap : I8 -> U64
		to_u64_try : I8 -> Try(U64, [OutOfRange])
		to_u128_wrap : I8 -> U128
		to_u128_try : I8 -> Try(U128, [OutOfRange])
		to_f32 : I8 -> F32
		to_f64 : I8 -> F64
		to_dec : I8 -> Dec
		encode : I8, fmt -> Try(encoded, err) where [fmt.encode_i8 : fmt, I8 -> Try(encoded, err)]
		decode : src, fmt -> (Try(I8, err), src) where [fmt.decode_i8 : fmt, src -> (Try(I8, err), src)]
	}
	U16 :: [ProvidedByCompiler].{
		parser_for : _
		encoder_for : _
		default : () -> U16
		highest : U16
		lowest : U16
		to_str : U16 -> Str
		is_zero : U16 -> Bool
		is_eq : U16, U16 -> Bool
		to_hash : U16, Hasher -> Hasher
		is_gt : U16, U16 -> Bool
		is_gte : U16, U16 -> Bool
		is_lt : U16, U16 -> Bool
		is_lte : U16, U16 -> Bool
		order_relative_to : U16, U16 -> [Before, Same, After]
		is_even : U16 -> Bool
		is_odd : U16 -> Bool
		is_multiple_of : U16, U16 -> Bool
		max : U16, U16 -> U16
		min : U16, U16 -> U16
		plus : U16, U16 -> U16
		plus_wrap : U16, U16 -> U16
		plus_overflows : U16, U16 -> Bool
		plus_try : U16, U16 -> Try(U16, [Overflow])
		range_len_if_known : U16, U16, U16, [Exclusive, Inclusive] -> Try(U64, [Unknown])
		range_iter : U16, U16, U16, [Exclusive, Inclusive], [To, From], Try(U64, [Unknown]) -> Iter(U16)
		range_exclusive_to : U16, U16 -> Range(U16)
		range_inclusive_to : U16, U16 -> Range(U16)
		range_exclusive_from : U16, U16 -> Range(U16)
		range_inclusive_from : U16, U16 -> Range(U16)
		plus_saturated : U16, U16 -> U16
		minus : U16, U16 -> U16
		minus_wrap : U16, U16 -> U16
		minus_overflows : U16, U16 -> Bool
		minus_try : U16, U16 -> Try(U16, [Overflow])
		minus_saturated : U16, U16 -> U16
		times : U16, U16 -> U16
		times_wrap : U16, U16 -> U16
		times_overflows : U16, U16 -> Bool
		times_try : U16, U16 -> Try(U16, [Overflow])
		times_saturated : U16, U16 -> U16
		pow : U16, U16 -> U16
		pow_try : U16, U16 -> Try(U16, [Overflow])
		div_by : U16, U16 -> U16
		div_try : U16, U16 -> Try(U16, [DivByZero])
		div_ceil_by : U16, U16 -> U16
		div_ceil_try : U16, U16 -> Try(U16, [DivByZero])
		div_floor_by : U16, U16 -> U16
		div_trunc_by : U16, U16 -> U16
		rem_by : U16, U16 -> U16
		mod_by : U16, U16 -> U16
		abs_diff : U16, U16 -> U16
		shl_wrap : U16, U8 -> U16
		shr_wrap : U16, U8 -> U16
		shr_zf_wrap : U16, U8 -> U16
		bitwise_and : U16, U16 -> U16
		bitwise_or : U16, U16 -> U16
		bitwise_xor : U16, U16 -> U16
		bitwise_not : U16 -> U16
		count_leading_zero_bits : U16 -> U8
		count_trailing_zero_bits : U16 -> U8
		count_one_bits : U16 -> U8
		from_le_bytes : List(U8), U64 -> Try(U16, [OutOfBounds])
		to : U16, U16 -> Iter(U16)
		until : U16, U16 -> Iter(U16)
		from_int_digits : List(U8) -> Try(U16, [OutOfRange])
		from_numeral : Numeral -> Try(U16, [InvalidNumeral(Str)])
		from_str : Str -> Try(U16, [BadNumStr])
		from_str_prefix : Str -> Try({ value : U16, rest : Str }, [OutOfRange, NotANumber])
		from_utf8_prefix : List(U8) -> Try({ value : U16, rest : List(U8) }, [OutOfRange, NotANumber])
		to_i8_wrap : U16 -> I8
		to_i8_try : U16 -> Try(I8, [OutOfRange])
		to_i16_wrap : U16 -> I16
		to_i16_try : U16 -> Try(I16, [OutOfRange])
		to_i32 : U16 -> I32
		to_i64 : U16 -> I64
		to_i128 : U16 -> I128
		to_u8_wrap : U16 -> U8
		to_u8_try : U16 -> Try(U8, [OutOfRange])
		to_u16 : U16 -> U16
		to_u16_try : U16 -> Try(U16, _never_fails)
		to_u16_wrap : U16 -> U16
		to_u32 : U16 -> U32
		to_u64 : U16 -> U64
		to_u128 : U16 -> U128
		to_f32 : U16 -> F32
		to_f64 : U16 -> F64
		to_dec : U16 -> Dec
		encode : U16, fmt -> Try(encoded, err) where [fmt.encode_u16 : fmt, U16 -> Try(encoded, err)]
		decode : src, fmt -> (Try(U16, err), src) where [fmt.decode_u16 : fmt, src -> (Try(U16, err), src)]
	}
	I16 :: [ProvidedByCompiler].{
		parser_for : _
		encoder_for : _
		default : () -> I16
		highest : I16
		lowest : I16
		to_str : I16 -> Str
		is_zero : I16 -> Bool
		is_negative : I16 -> Bool
		is_positive : I16 -> Bool
		is_eq : I16, I16 -> Bool
		to_hash : I16, Hasher -> Hasher
		is_gt : I16, I16 -> Bool
		is_gte : I16, I16 -> Bool
		is_lt : I16, I16 -> Bool
		is_lte : I16, I16 -> Bool
		order_relative_to : I16, I16 -> [Before, Same, After]
		is_even : I16 -> Bool
		is_odd : I16 -> Bool
		is_multiple_of : I16, I16 -> Bool
		max : I16, I16 -> I16
		min : I16, I16 -> I16
		negate : I16 -> I16
		abs : I16 -> I16
		plus : I16, I16 -> I16
		plus_wrap : I16, I16 -> I16
		plus_overflows : I16, I16 -> Bool
		plus_try : I16, I16 -> Try(I16, [Overflow])
		range_len_if_known : I16, I16, I16, [Exclusive, Inclusive] -> Try(U64, [Unknown])
		range_iter : I16, I16, I16, [Exclusive, Inclusive], [To, From], Try(U64, [Unknown]) -> Iter(I16)
		range_exclusive_to : I16, I16 -> Range(I16)
		range_inclusive_to : I16, I16 -> Range(I16)
		range_exclusive_from : I16, I16 -> Range(I16)
		range_inclusive_from : I16, I16 -> Range(I16)
		plus_saturated : I16, I16 -> I16
		minus : I16, I16 -> I16
		minus_wrap : I16, I16 -> I16
		minus_overflows : I16, I16 -> Bool
		minus_try : I16, I16 -> Try(I16, [Overflow])
		minus_saturated : I16, I16 -> I16
		times : I16, I16 -> I16
		times_wrap : I16, I16 -> I16
		times_overflows : I16, I16 -> Bool
		times_try : I16, I16 -> Try(I16, [Overflow])
		times_saturated : I16, I16 -> I16
		pow : I16, I16 -> I16
		pow_try : I16, I16 -> Try(I16, [Overflow, Underflow])
		div_by : I16, I16 -> I16
		div_try : I16, I16 -> Try(I16, [DivByZero, Overflow])
		div_ceil_by : I16, I16 -> I16
		div_ceil_try : I16, I16 -> Try(I16, [DivByZero, Overflow])
		div_floor_by : I16, I16 -> I16
		div_trunc_by : I16, I16 -> I16
		rem_by : I16, I16 -> I16
		mod_by : I16, I16 -> I16
		abs_diff : I16, I16 -> U16
		shl_wrap : I16, U8 -> I16
		shr_wrap : I16, U8 -> I16
		shr_zf_wrap : I16, U8 -> I16
		bitwise_and : I16, I16 -> I16
		bitwise_or : I16, I16 -> I16
		bitwise_xor : I16, I16 -> I16
		bitwise_not : I16 -> I16
		count_leading_zero_bits : I16 -> U8
		count_trailing_zero_bits : I16 -> U8
		count_one_bits : I16 -> U8
		from_le_bytes : List(U8), U64 -> Try(I16, [OutOfBounds])
		to : I16, I16 -> Iter(I16)
		until : I16, I16 -> Iter(I16)
		from_int_digits : List(U8) -> Try(I16, [OutOfRange])
		from_numeral : Numeral -> Try(I16, [InvalidNumeral(Str)])
		from_str : Str -> Try(I16, [BadNumStr])
		from_str_prefix : Str -> Try({ value : I16, rest : Str }, [OutOfRange, NotANumber])
		from_utf8_prefix : List(U8) -> Try({ value : I16, rest : List(U8) }, [OutOfRange, NotANumber])
		to_i8_wrap : I16 -> I8
		to_i8_try : I16 -> Try(I8, [OutOfRange])
		to_i16 : I16 -> I16
		to_i16_try : I16 -> Try(I16, _never_fails)
		to_i16_wrap : I16 -> I16
		to_i32 : I16 -> I32
		to_i64 : I16 -> I64
		to_i128 : I16 -> I128
		to_u8_wrap : I16 -> U8
		to_u8_try : I16 -> Try(U8, [OutOfRange])
		to_u16_wrap : I16 -> U16
		to_u16_try : I16 -> Try(U16, [OutOfRange])
		to_u32_wrap : I16 -> U32
		to_u32_try : I16 -> Try(U32, [OutOfRange])
		to_u64_wrap : I16 -> U64
		to_u64_try : I16 -> Try(U64, [OutOfRange])
		to_u128_wrap : I16 -> U128
		to_u128_try : I16 -> Try(U128, [OutOfRange])
		to_f32 : I16 -> F32
		to_f64 : I16 -> F64
		to_dec : I16 -> Dec
		encode : I16, fmt -> Try(encoded, err) where [fmt.encode_i16 : fmt, I16 -> Try(encoded, err)]
		decode : src, fmt -> (Try(I16, err), src) where [fmt.decode_i16 : fmt, src -> (Try(I16, err), src)]
	}
	U32 :: [ProvidedByCompiler].{
		parser_for : _
		encoder_for : _
		default : () -> U32
		highest : U32
		lowest : U32
		to_str : U32 -> Str
		is_zero : U32 -> Bool
		is_eq : U32, U32 -> Bool
		to_hash : U32, Hasher -> Hasher
		is_gt : U32, U32 -> Bool
		is_gte : U32, U32 -> Bool
		is_lt : U32, U32 -> Bool
		is_lte : U32, U32 -> Bool
		order_relative_to : U32, U32 -> [Before, Same, After]
		is_even : U32 -> Bool
		is_odd : U32 -> Bool
		is_multiple_of : U32, U32 -> Bool
		max : U32, U32 -> U32
		min : U32, U32 -> U32
		plus : U32, U32 -> U32
		plus_wrap : U32, U32 -> U32
		plus_overflows : U32, U32 -> Bool
		plus_try : U32, U32 -> Try(U32, [Overflow])
		range_len_if_known : U32, U32, U32, [Exclusive, Inclusive] -> Try(U64, [Unknown])
		range_iter : U32, U32, U32, [Exclusive, Inclusive], [To, From], Try(U64, [Unknown]) -> Iter(U32)
		range_exclusive_to : U32, U32 -> Range(U32)
		range_inclusive_to : U32, U32 -> Range(U32)
		range_exclusive_from : U32, U32 -> Range(U32)
		range_inclusive_from : U32, U32 -> Range(U32)
		plus_saturated : U32, U32 -> U32
		minus : U32, U32 -> U32
		minus_wrap : U32, U32 -> U32
		minus_overflows : U32, U32 -> Bool
		minus_try : U32, U32 -> Try(U32, [Overflow])
		minus_saturated : U32, U32 -> U32
		times : U32, U32 -> U32
		times_wrap : U32, U32 -> U32
		times_overflows : U32, U32 -> Bool
		times_try : U32, U32 -> Try(U32, [Overflow])
		times_saturated : U32, U32 -> U32
		pow : U32, U32 -> U32
		pow_try : U32, U32 -> Try(U32, [Overflow])
		div_by : U32, U32 -> U32
		div_try : U32, U32 -> Try(U32, [DivByZero])
		div_ceil_by : U32, U32 -> U32
		div_ceil_try : U32, U32 -> Try(U32, [DivByZero])
		div_floor_by : U32, U32 -> U32
		div_trunc_by : U32, U32 -> U32
		rem_by : U32, U32 -> U32
		mod_by : U32, U32 -> U32
		abs_diff : U32, U32 -> U32
		shl_wrap : U32, U8 -> U32
		shr_wrap : U32, U8 -> U32
		shr_zf_wrap : U32, U8 -> U32
		bitwise_and : U32, U32 -> U32
		bitwise_or : U32, U32 -> U32
		bitwise_xor : U32, U32 -> U32
		bitwise_not : U32 -> U32
		count_leading_zero_bits : U32 -> U8
		count_trailing_zero_bits : U32 -> U8
		count_one_bits : U32 -> U8
		from_le_bytes : List(U8), U64 -> Try(U32, [OutOfBounds])
		to : U32, U32 -> Iter(U32)
		until : U32, U32 -> Iter(U32)
		from_int_digits : List(U8) -> Try(U32, [OutOfRange])
		from_numeral : Numeral -> Try(U32, [InvalidNumeral(Str)])
		from_str : Str -> Try(U32, [BadNumStr])
		from_str_prefix : Str -> Try({ value : U32, rest : Str }, [OutOfRange, NotANumber])
		from_utf8_prefix : List(U8) -> Try({ value : U32, rest : List(U8) }, [OutOfRange, NotANumber])
		to_i8_wrap : U32 -> I8
		to_i8_try : U32 -> Try(I8, [OutOfRange])
		to_i16_wrap : U32 -> I16
		to_i16_try : U32 -> Try(I16, [OutOfRange])
		to_i32_wrap : U32 -> I32
		to_i32_try : U32 -> Try(I32, [OutOfRange])
		to_i64 : U32 -> I64
		to_i128 : U32 -> I128
		to_u8_wrap : U32 -> U8
		to_u8_try : U32 -> Try(U8, [OutOfRange])
		to_u16_wrap : U32 -> U16
		to_u16_try : U32 -> Try(U16, [OutOfRange])
		to_u32 : U32 -> U32
		to_u32_try : U32 -> Try(U32, _never_fails)
		to_u32_wrap : U32 -> U32
		to_u64 : U32 -> U64
		to_u128 : U32 -> U128
		to_f32 : U32 -> F32
		to_f64 : U32 -> F64
		to_dec : U32 -> Dec
		encode : U32, fmt -> Try(encoded, err) where [fmt.encode_u32 : fmt, U32 -> Try(encoded, err)]
		decode : src, fmt -> (Try(U32, err), src) where [fmt.decode_u32 : fmt, src -> (Try(U32, err), src)]
	}
	I32 :: [ProvidedByCompiler].{
		parser_for : _
		encoder_for : _
		default : () -> I32
		highest : I32
		lowest : I32
		to_str : I32 -> Str
		is_zero : I32 -> Bool
		is_negative : I32 -> Bool
		is_positive : I32 -> Bool
		is_eq : I32, I32 -> Bool
		to_hash : I32, Hasher -> Hasher
		is_gt : I32, I32 -> Bool
		is_gte : I32, I32 -> Bool
		is_lt : I32, I32 -> Bool
		is_lte : I32, I32 -> Bool
		order_relative_to : I32, I32 -> [Before, Same, After]
		is_even : I32 -> Bool
		is_odd : I32 -> Bool
		is_multiple_of : I32, I32 -> Bool
		max : I32, I32 -> I32
		min : I32, I32 -> I32
		negate : I32 -> I32
		abs : I32 -> I32
		plus : I32, I32 -> I32
		plus_wrap : I32, I32 -> I32
		plus_overflows : I32, I32 -> Bool
		plus_try : I32, I32 -> Try(I32, [Overflow])
		range_len_if_known : I32, I32, I32, [Exclusive, Inclusive] -> Try(U64, [Unknown])
		range_iter : I32, I32, I32, [Exclusive, Inclusive], [To, From], Try(U64, [Unknown]) -> Iter(I32)
		range_exclusive_to : I32, I32 -> Range(I32)
		range_inclusive_to : I32, I32 -> Range(I32)
		range_exclusive_from : I32, I32 -> Range(I32)
		range_inclusive_from : I32, I32 -> Range(I32)
		plus_saturated : I32, I32 -> I32
		minus : I32, I32 -> I32
		minus_wrap : I32, I32 -> I32
		minus_overflows : I32, I32 -> Bool
		minus_try : I32, I32 -> Try(I32, [Overflow])
		minus_saturated : I32, I32 -> I32
		times : I32, I32 -> I32
		times_wrap : I32, I32 -> I32
		times_overflows : I32, I32 -> Bool
		times_try : I32, I32 -> Try(I32, [Overflow])
		times_saturated : I32, I32 -> I32
		pow : I32, I32 -> I32
		pow_try : I32, I32 -> Try(I32, [Overflow, Underflow])
		div_by : I32, I32 -> I32
		div_try : I32, I32 -> Try(I32, [DivByZero, Overflow])
		div_ceil_by : I32, I32 -> I32
		div_ceil_try : I32, I32 -> Try(I32, [DivByZero, Overflow])
		div_floor_by : I32, I32 -> I32
		div_trunc_by : I32, I32 -> I32
		rem_by : I32, I32 -> I32
		mod_by : I32, I32 -> I32
		abs_diff : I32, I32 -> U32
		shl_wrap : I32, U8 -> I32
		shr_wrap : I32, U8 -> I32
		shr_zf_wrap : I32, U8 -> I32
		bitwise_and : I32, I32 -> I32
		bitwise_or : I32, I32 -> I32
		bitwise_xor : I32, I32 -> I32
		bitwise_not : I32 -> I32
		count_leading_zero_bits : I32 -> U8
		count_trailing_zero_bits : I32 -> U8
		count_one_bits : I32 -> U8
		from_le_bytes : List(U8), U64 -> Try(I32, [OutOfBounds])
		to : I32, I32 -> Iter(I32)
		until : I32, I32 -> Iter(I32)
		from_int_digits : List(U8) -> Try(I32, [OutOfRange])
		from_numeral : Numeral -> Try(I32, [InvalidNumeral(Str)])
		from_str : Str -> Try(I32, [BadNumStr])
		from_str_prefix : Str -> Try({ value : I32, rest : Str }, [OutOfRange, NotANumber])
		from_utf8_prefix : List(U8) -> Try({ value : I32, rest : List(U8) }, [OutOfRange, NotANumber])
		to_i8_wrap : I32 -> I8
		to_i8_try : I32 -> Try(I8, [OutOfRange])
		to_i16_wrap : I32 -> I16
		to_i16_try : I32 -> Try(I16, [OutOfRange])
		to_i32 : I32 -> I32
		to_i32_try : I32 -> Try(I32, _never_fails)
		to_i32_wrap : I32 -> I32
		to_i64 : I32 -> I64
		to_i128 : I32 -> I128
		to_u8_wrap : I32 -> U8
		to_u8_try : I32 -> Try(U8, [OutOfRange])
		to_u16_wrap : I32 -> U16
		to_u16_try : I32 -> Try(U16, [OutOfRange])
		to_u32_wrap : I32 -> U32
		to_u32_try : I32 -> Try(U32, [OutOfRange])
		to_u64_wrap : I32 -> U64
		to_u64_try : I32 -> Try(U64, [OutOfRange])
		to_u128_wrap : I32 -> U128
		to_u128_try : I32 -> Try(U128, [OutOfRange])
		to_f32 : I32 -> F32
		to_f64 : I32 -> F64
		to_dec : I32 -> Dec
		encode : I32, fmt -> Try(encoded, err) where [fmt.encode_i32 : fmt, I32 -> Try(encoded, err)]
		decode : src, fmt -> (Try(I32, err), src) where [fmt.decode_i32 : fmt, src -> (Try(I32, err), src)]
	}
	U64 :: [ProvidedByCompiler].{
		parser_for : _
		encoder_for : _
		default : () -> U64
		highest : U64
		lowest : U64
		to_str : U64 -> Str
		is_zero : U64 -> Bool
		is_eq : U64, U64 -> Bool
		to_hash : U64, Hasher -> Hasher
		is_gt : U64, U64 -> Bool
		is_gte : U64, U64 -> Bool
		is_lt : U64, U64 -> Bool
		is_lte : U64, U64 -> Bool
		order_relative_to : U64, U64 -> [Before, Same, After]
		is_even : U64 -> Bool
		is_odd : U64 -> Bool
		is_multiple_of : U64, U64 -> Bool
		max : U64, U64 -> U64
		min : U64, U64 -> U64
		plus : U64, U64 -> U64
		plus_wrap : U64, U64 -> U64
		plus_overflows : U64, U64 -> Bool
		plus_try : U64, U64 -> Try(U64, [Overflow])
		range_len_if_known : U64, U64, U64, [Exclusive, Inclusive] -> Try(U64, [Unknown])
		range_iter : U64, U64, U64, [Exclusive, Inclusive], [To, From], Try(U64, [Unknown]) -> Iter(U64)
		range_exclusive_to : U64, U64 -> Range(U64)
		range_inclusive_to : U64, U64 -> Range(U64)
		range_exclusive_from : U64, U64 -> Range(U64)
		range_inclusive_from : U64, U64 -> Range(U64)
		plus_saturated : U64, U64 -> U64
		minus : U64, U64 -> U64
		minus_wrap : U64, U64 -> U64
		minus_overflows : U64, U64 -> Bool
		minus_try : U64, U64 -> Try(U64, [Overflow])
		minus_saturated : U64, U64 -> U64
		times : U64, U64 -> U64
		times_wrap : U64, U64 -> U64
		times_overflows : U64, U64 -> Bool
		times_try : U64, U64 -> Try(U64, [Overflow])
		times_saturated : U64, U64 -> U64
		pow : U64, U64 -> U64
		pow_try : U64, U64 -> Try(U64, [Overflow])
		div_by : U64, U64 -> U64
		div_try : U64, U64 -> Try(U64, [DivByZero])
		div_ceil_by : U64, U64 -> U64
		div_ceil_try : U64, U64 -> Try(U64, [DivByZero])
		div_floor_by : U64, U64 -> U64
		div_trunc_by : U64, U64 -> U64
		rem_by : U64, U64 -> U64
		mod_by : U64, U64 -> U64
		abs_diff : U64, U64 -> U64
		shl_wrap : U64, U8 -> U64
		shr_wrap : U64, U8 -> U64
		shr_zf_wrap : U64, U8 -> U64
		bitwise_and : U64, U64 -> U64
		bitwise_or : U64, U64 -> U64
		bitwise_xor : U64, U64 -> U64
		bitwise_not : U64 -> U64
		count_leading_zero_bits : U64 -> U8
		count_trailing_zero_bits : U64 -> U8
		count_one_bits : U64 -> U8
		from_le_bytes : List(U8), U64 -> Try(U64, [OutOfBounds])
		append_le_bytes_to : U64, List(U8), U8 -> Try(List(U8), [OutOfBounds])
		to : U64, U64 -> Iter(U64)
		until : U64, U64 -> Iter(U64)
		from_int_digits : List(U8) -> Try(U64, [OutOfRange])
		from_numeral : Numeral -> Try(U64, [InvalidNumeral(Str)])
		from_str : Str -> Try(U64, [BadNumStr])
		from_str_prefix : Str -> Try({ value : U64, rest : Str }, [OutOfRange, NotANumber])
		from_utf8_prefix : List(U8) -> Try({ value : U64, rest : List(U8) }, [OutOfRange, NotANumber])
		to_i8_wrap : U64 -> I8
		to_i8_try : U64 -> Try(I8, [OutOfRange])
		to_i16_wrap : U64 -> I16
		to_i16_try : U64 -> Try(I16, [OutOfRange])
		to_i32_wrap : U64 -> I32
		to_i32_try : U64 -> Try(I32, [OutOfRange])
		to_i64_wrap : U64 -> I64
		to_i64_try : U64 -> Try(I64, [OutOfRange])
		to_i128 : U64 -> I128
		to_u8_wrap : U64 -> U8
		to_u8_try : U64 -> Try(U8, [OutOfRange])
		to_u16_wrap : U64 -> U16
		to_u16_try : U64 -> Try(U16, [OutOfRange])
		to_u32_wrap : U64 -> U32
		to_u32_try : U64 -> Try(U32, [OutOfRange])
		to_u64 : U64 -> U64
		to_u64_try : U64 -> Try(U64, _never_fails)
		to_u64_wrap : U64 -> U64
		to_u128 : U64 -> U128
		to_f32 : U64 -> F32
		to_f64 : U64 -> F64
		to_dec : U64 -> Dec
		encode : U64, fmt -> Try(encoded, err) where [fmt.encode_u64 : fmt, U64 -> Try(encoded, err)]
		decode : src, fmt -> (Try(U64, err), src) where [fmt.decode_u64 : fmt, src -> (Try(U64, err), src)]
	}
	I64 :: [ProvidedByCompiler].{
		parser_for : _
		encoder_for : _
		default : () -> I64
		highest : I64
		lowest : I64
		to_str : I64 -> Str
		is_zero : I64 -> Bool
		is_negative : I64 -> Bool
		is_positive : I64 -> Bool
		is_eq : I64, I64 -> Bool
		to_hash : I64, Hasher -> Hasher
		is_gt : I64, I64 -> Bool
		is_gte : I64, I64 -> Bool
		is_lt : I64, I64 -> Bool
		is_lte : I64, I64 -> Bool
		order_relative_to : I64, I64 -> [Before, Same, After]
		is_even : I64 -> Bool
		is_odd : I64 -> Bool
		is_multiple_of : I64, I64 -> Bool
		max : I64, I64 -> I64
		min : I64, I64 -> I64
		negate : I64 -> I64
		abs : I64 -> I64
		plus : I64, I64 -> I64
		plus_wrap : I64, I64 -> I64
		plus_overflows : I64, I64 -> Bool
		plus_try : I64, I64 -> Try(I64, [Overflow])
		range_len_if_known : I64, I64, I64, [Exclusive, Inclusive] -> Try(U64, [Unknown])
		range_iter : I64, I64, I64, [Exclusive, Inclusive], [To, From], Try(U64, [Unknown]) -> Iter(I64)
		range_exclusive_to : I64, I64 -> Range(I64)
		range_inclusive_to : I64, I64 -> Range(I64)
		range_exclusive_from : I64, I64 -> Range(I64)
		range_inclusive_from : I64, I64 -> Range(I64)
		plus_saturated : I64, I64 -> I64
		minus : I64, I64 -> I64
		minus_wrap : I64, I64 -> I64
		minus_overflows : I64, I64 -> Bool
		minus_try : I64, I64 -> Try(I64, [Overflow])
		minus_saturated : I64, I64 -> I64
		times : I64, I64 -> I64
		times_wrap : I64, I64 -> I64
		times_overflows : I64, I64 -> Bool
		times_try : I64, I64 -> Try(I64, [Overflow])
		times_saturated : I64, I64 -> I64
		pow : I64, I64 -> I64
		pow_try : I64, I64 -> Try(I64, [Overflow, Underflow])
		div_by : I64, I64 -> I64
		div_try : I64, I64 -> Try(I64, [DivByZero, Overflow])
		div_ceil_by : I64, I64 -> I64
		div_ceil_try : I64, I64 -> Try(I64, [DivByZero, Overflow])
		div_floor_by : I64, I64 -> I64
		div_trunc_by : I64, I64 -> I64
		rem_by : I64, I64 -> I64
		mod_by : I64, I64 -> I64
		abs_diff : I64, I64 -> U64
		shl_wrap : I64, U8 -> I64
		shr_wrap : I64, U8 -> I64
		shr_zf_wrap : I64, U8 -> I64
		bitwise_and : I64, I64 -> I64
		bitwise_or : I64, I64 -> I64
		bitwise_xor : I64, I64 -> I64
		bitwise_not : I64 -> I64
		count_leading_zero_bits : I64 -> U8
		count_trailing_zero_bits : I64 -> U8
		count_one_bits : I64 -> U8
		from_le_bytes : List(U8), U64 -> Try(I64, [OutOfBounds])
		to : I64, I64 -> Iter(I64)
		until : I64, I64 -> Iter(I64)
		from_int_digits : List(U8) -> Try(I64, [OutOfRange])
		from_numeral : Numeral -> Try(I64, [InvalidNumeral(Str)])
		from_str : Str -> Try(I64, [BadNumStr])
		from_str_prefix : Str -> Try({ value : I64, rest : Str }, [OutOfRange, NotANumber])
		from_utf8_prefix : List(U8) -> Try({ value : I64, rest : List(U8) }, [OutOfRange, NotANumber])
		to_i8_wrap : I64 -> I8
		to_i8_try : I64 -> Try(I8, [OutOfRange])
		to_i16_wrap : I64 -> I16
		to_i16_try : I64 -> Try(I16, [OutOfRange])
		to_i32_wrap : I64 -> I32
		to_i32_try : I64 -> Try(I32, [OutOfRange])
		to_i64 : I64 -> I64
		to_i64_try : I64 -> Try(I64, _never_fails)
		to_i64_wrap : I64 -> I64
		to_i128 : I64 -> I128
		to_u8_wrap : I64 -> U8
		to_u8_try : I64 -> Try(U8, [OutOfRange])
		to_u16_wrap : I64 -> U16
		to_u16_try : I64 -> Try(U16, [OutOfRange])
		to_u32_wrap : I64 -> U32
		to_u32_try : I64 -> Try(U32, [OutOfRange])
		to_u64_wrap : I64 -> U64
		to_u64_try : I64 -> Try(U64, [OutOfRange])
		to_u128_wrap : I64 -> U128
		to_u128_try : I64 -> Try(U128, [OutOfRange])
		to_f32 : I64 -> F32
		to_f64 : I64 -> F64
		to_dec : I64 -> Dec
		encode : I64, fmt -> Try(encoded, err) where [fmt.encode_i64 : fmt, I64 -> Try(encoded, err)]
		decode : src, fmt -> (Try(I64, err), src) where [fmt.decode_i64 : fmt, src -> (Try(I64, err), src)]
	}
	U128 :: [ProvidedByCompiler].{
		parser_for : _
		encoder_for : _
		default : () -> U128
		highest : U128
		lowest : U128
		to_str : U128 -> Str
		is_zero : U128 -> Bool
		is_eq : U128, U128 -> Bool
		to_hash : U128, Hasher -> Hasher
		is_gt : U128, U128 -> Bool
		is_gte : U128, U128 -> Bool
		is_lt : U128, U128 -> Bool
		is_lte : U128, U128 -> Bool
		order_relative_to : U128, U128 -> [Before, Same, After]
		is_even : U128 -> Bool
		is_odd : U128 -> Bool
		is_multiple_of : U128, U128 -> Bool
		max : U128, U128 -> U128
		min : U128, U128 -> U128
		plus : U128, U128 -> U128
		plus_wrap : U128, U128 -> U128
		plus_overflows : U128, U128 -> Bool
		plus_try : U128, U128 -> Try(U128, [Overflow])
		range_len_if_known : U128, U128, U128, [Exclusive, Inclusive] -> Try(U64, [Unknown])
		range_iter : U128, U128, U128, [Exclusive, Inclusive], [To, From], Try(U64, [Unknown]) -> Iter(U128)
		range_exclusive_to : U128, U128 -> Range(U128)
		range_inclusive_to : U128, U128 -> Range(U128)
		range_exclusive_from : U128, U128 -> Range(U128)
		range_inclusive_from : U128, U128 -> Range(U128)
		plus_saturated : U128, U128 -> U128
		minus : U128, U128 -> U128
		minus_wrap : U128, U128 -> U128
		minus_overflows : U128, U128 -> Bool
		minus_try : U128, U128 -> Try(U128, [Overflow])
		minus_saturated : U128, U128 -> U128
		times : U128, U128 -> U128
		times_wrap : U128, U128 -> U128
		times_overflows : U128, U128 -> Bool
		times_try : U128, U128 -> Try(U128, [Overflow])
		times_saturated : U128, U128 -> U128
		pow : U128, U128 -> U128
		pow_try : U128, U128 -> Try(U128, [Overflow])
		div_by : U128, U128 -> U128
		div_try : U128, U128 -> Try(U128, [DivByZero])
		div_ceil_by : U128, U128 -> U128
		div_ceil_try : U128, U128 -> Try(U128, [DivByZero])
		div_floor_by : U128, U128 -> U128
		div_trunc_by : U128, U128 -> U128
		rem_by : U128, U128 -> U128
		mod_by : U128, U128 -> U128
		abs_diff : U128, U128 -> U128
		shl_wrap : U128, U8 -> U128
		shr_wrap : U128, U8 -> U128
		shr_zf_wrap : U128, U8 -> U128
		bitwise_and : U128, U128 -> U128
		bitwise_or : U128, U128 -> U128
		bitwise_xor : U128, U128 -> U128
		bitwise_not : U128 -> U128
		count_leading_zero_bits : U128 -> U8
		count_trailing_zero_bits : U128 -> U8
		count_one_bits : U128 -> U8
		from_le_bytes : List(U8), U64 -> Try(U128, [OutOfBounds])
		to : U128, U128 -> Iter(U128)
		until : U128, U128 -> Iter(U128)
		from_int_digits : List(U8) -> Try(U128, [OutOfRange])
		from_numeral : Numeral -> Try(U128, [InvalidNumeral(Str)])
		from_str : Str -> Try(U128, [BadNumStr])
		from_str_prefix : Str -> Try({ value : U128, rest : Str }, [OutOfRange, NotANumber])
		from_utf8_prefix : List(U8) -> Try({ value : U128, rest : List(U8) }, [OutOfRange, NotANumber])
		to_i8_wrap : U128 -> I8
		to_i8_try : U128 -> Try(I8, [OutOfRange])
		to_i16_wrap : U128 -> I16
		to_i16_try : U128 -> Try(I16, [OutOfRange])
		to_i32_wrap : U128 -> I32
		to_i32_try : U128 -> Try(I32, [OutOfRange])
		to_i64_wrap : U128 -> I64
		to_i64_try : U128 -> Try(I64, [OutOfRange])
		to_i128_wrap : U128 -> I128
		to_i128_try : U128 -> Try(I128, [OutOfRange])
		to_u8_wrap : U128 -> U8
		to_u8_try : U128 -> Try(U8, [OutOfRange])
		to_u16_wrap : U128 -> U16
		to_u16_try : U128 -> Try(U16, [OutOfRange])
		to_u32_wrap : U128 -> U32
		to_u32_try : U128 -> Try(U32, [OutOfRange])
		to_u64_wrap : U128 -> U64
		to_u64_try : U128 -> Try(U64, [OutOfRange])
		to_u128 : U128 -> U128
		to_u128_try : U128 -> Try(U128, _never_fails)
		to_u128_wrap : U128 -> U128
		to_f32 : U128 -> F32
		to_f64 : U128 -> F64
		to_dec_try : U128 -> Try(Dec, [OutOfRange])
		encode : U128, fmt -> Try(encoded, err) where [fmt.encode_u128 : fmt, U128 -> Try(encoded, err)]
		decode : src, fmt -> (Try(U128, err), src) where [fmt.decode_u128 : fmt, src -> (Try(U128, err), src)]
	}
	I128 :: [ProvidedByCompiler].{
		parser_for : _
		encoder_for : _
		default : () -> I128
		highest : I128
		lowest : I128
		to_str : I128 -> Str
		is_zero : I128 -> Bool
		is_negative : I128 -> Bool
		is_positive : I128 -> Bool
		is_eq : I128, I128 -> Bool
		to_hash : I128, Hasher -> Hasher
		is_gt : I128, I128 -> Bool
		is_gte : I128, I128 -> Bool
		is_lt : I128, I128 -> Bool
		is_lte : I128, I128 -> Bool
		order_relative_to : I128, I128 -> [Before, Same, After]
		is_even : I128 -> Bool
		is_odd : I128 -> Bool
		is_multiple_of : I128, I128 -> Bool
		max : I128, I128 -> I128
		min : I128, I128 -> I128
		negate : I128 -> I128
		abs : I128 -> I128
		plus : I128, I128 -> I128
		plus_wrap : I128, I128 -> I128
		plus_overflows : I128, I128 -> Bool
		plus_try : I128, I128 -> Try(I128, [Overflow])
		range_len_if_known : I128, I128, I128, [Exclusive, Inclusive] -> Try(U64, [Unknown])
		range_iter : I128, I128, I128, [Exclusive, Inclusive], [To, From], Try(U64, [Unknown]) -> Iter(I128)
		range_exclusive_to : I128, I128 -> Range(I128)
		range_inclusive_to : I128, I128 -> Range(I128)
		range_exclusive_from : I128, I128 -> Range(I128)
		range_inclusive_from : I128, I128 -> Range(I128)
		plus_saturated : I128, I128 -> I128
		minus : I128, I128 -> I128
		minus_wrap : I128, I128 -> I128
		minus_overflows : I128, I128 -> Bool
		minus_try : I128, I128 -> Try(I128, [Overflow])
		minus_saturated : I128, I128 -> I128
		times : I128, I128 -> I128
		times_wrap : I128, I128 -> I128
		times_overflows : I128, I128 -> Bool
		times_try : I128, I128 -> Try(I128, [Overflow])
		times_saturated : I128, I128 -> I128
		pow : I128, I128 -> I128
		pow_try : I128, I128 -> Try(I128, [Overflow, Underflow])
		div_by : I128, I128 -> I128
		div_try : I128, I128 -> Try(I128, [DivByZero, Overflow])
		div_ceil_by : I128, I128 -> I128
		div_ceil_try : I128, I128 -> Try(I128, [DivByZero, Overflow])
		div_floor_by : I128, I128 -> I128
		div_trunc_by : I128, I128 -> I128
		rem_by : I128, I128 -> I128
		mod_by : I128, I128 -> I128
		abs_diff : I128, I128 -> U128
		shl_wrap : I128, U8 -> I128
		shr_wrap : I128, U8 -> I128
		shr_zf_wrap : I128, U8 -> I128
		bitwise_and : I128, I128 -> I128
		bitwise_or : I128, I128 -> I128
		bitwise_xor : I128, I128 -> I128
		bitwise_not : I128 -> I128
		count_leading_zero_bits : I128 -> U8
		count_trailing_zero_bits : I128 -> U8
		count_one_bits : I128 -> U8
		from_le_bytes : List(U8), U64 -> Try(I128, [OutOfBounds])
		to : I128, I128 -> Iter(I128)
		until : I128, I128 -> Iter(I128)
		from_int_digits : List(U8) -> Try(I128, [OutOfRange])
		from_numeral : Numeral -> Try(I128, [InvalidNumeral(Str)])
		from_str : Str -> Try(I128, [BadNumStr])
		from_str_prefix : Str -> Try({ value : I128, rest : Str }, [OutOfRange, NotANumber])
		from_utf8_prefix : List(U8) -> Try({ value : I128, rest : List(U8) }, [OutOfRange, NotANumber])
		to_i8_wrap : I128 -> I8
		to_i8_try : I128 -> Try(I8, [OutOfRange])
		to_i16_wrap : I128 -> I16
		to_i16_try : I128 -> Try(I16, [OutOfRange])
		to_i32_wrap : I128 -> I32
		to_i32_try : I128 -> Try(I32, [OutOfRange])
		to_i64_wrap : I128 -> I64
		to_i64_try : I128 -> Try(I64, [OutOfRange])
		to_i128 : I128 -> I128
		to_i128_try : I128 -> Try(I128, _never_fails)
		to_i128_wrap : I128 -> I128
		to_u8_wrap : I128 -> U8
		to_u8_try : I128 -> Try(U8, [OutOfRange])
		to_u16_wrap : I128 -> U16
		to_u16_try : I128 -> Try(U16, [OutOfRange])
		to_u32_wrap : I128 -> U32
		to_u32_try : I128 -> Try(U32, [OutOfRange])
		to_u64_wrap : I128 -> U64
		to_u64_try : I128 -> Try(U64, [OutOfRange])
		to_u128_wrap : I128 -> U128
		to_u128_try : I128 -> Try(U128, [OutOfRange])
		to_f32 : I128 -> F32
		to_f64 : I128 -> F64
		to_dec_try : I128 -> Try(Dec, [OutOfRange])
		encode : I128, fmt -> Try(encoded, err) where [fmt.encode_i128 : fmt, I128 -> Try(encoded, err)]
		decode : src, fmt -> (Try(I128, err), src) where [fmt.decode_i128 : fmt, src -> (Try(I128, err), src)]
	}
	Dec :: [ProvidedByCompiler].{
		parser_for : _
		encoder_for : _
		default : () -> Dec
		highest : Dec
		lowest : Dec
		e : Dec
		pi : Dec
		tau : Dec
		to_attos : Dec -> I128
		from_attos : I128 -> Dec
		to_str : Dec -> Str
		is_zero : Dec -> Bool
		is_negative : Dec -> Bool
		is_positive : Dec -> Bool
		is_eq : Dec, Dec -> Bool
		to_hash : Dec, Hasher -> Hasher
		is_gt : Dec, Dec -> Bool
		is_gte : Dec, Dec -> Bool
		is_lt : Dec, Dec -> Bool
		is_lte : Dec, Dec -> Bool
		order_relative_to : Dec, Dec -> [Before, Same, After]
		max : Dec, Dec -> Dec
		min : Dec, Dec -> Dec
		is_approx_eq : Dec, Dec, { rel : Dec, abs : Dec } -> Bool
		negate : Dec -> Dec
		abs : Dec -> Dec
		plus : Dec, Dec -> Dec
		plus_try : Dec, Dec -> Try(Dec, [Overflow])
		range_len_if_known : Dec, Dec, Dec, [Exclusive, Inclusive] -> Try(U64, [Unknown])
		range_iter : Dec, Dec, Dec, [Exclusive, Inclusive], [To, From], Try(U64, [Unknown]) -> Iter(Dec)
		range_exclusive_to : Dec, Dec -> Range(Dec)
		range_inclusive_to : Dec, Dec -> Range(Dec)
		range_exclusive_from : Dec, Dec -> Range(Dec)
		range_inclusive_from : Dec, Dec -> Range(Dec)
		plus_saturated : Dec, Dec -> Dec
		minus : Dec, Dec -> Dec
		minus_try : Dec, Dec -> Try(Dec, [Overflow])
		minus_saturated : Dec, Dec -> Dec
		times : Dec, Dec -> Dec
		times_saturated : Dec, Dec -> Dec
		pow : Dec, Dec -> Dec
		sqrt : Dec -> Dec
		sqrt_try : Dec -> Try(Dec, [SqrtOfNegative])
		sin : Dec -> Dec
		cos : Dec -> Dec
		tan : Dec -> Dec
		asin : Dec -> Dec
		acos : Dec -> Dec
		atan : Dec -> Dec
		atan2 : { x : Dec, y : Dec } -> Dec
		div_by : Dec, Dec -> Dec
		div_trunc_by : Dec, Dec -> Dec
		div_floor_by : Dec, Dec -> Dec
		rem_by : Dec, Dec -> Dec
		abs_diff : Dec, Dec -> Dec
		round : Dec -> Dec
		round_try : Dec -> Try(Dec, [Overflow])
		floor : Dec -> Dec
		floor_try : Dec -> Try(Dec, [Overflow])
		ceiling : Dec -> Dec
		ceiling_try : Dec -> Try(Dec, [Overflow])
		trunc : Dec -> Dec
		round_to : Dec, { step : Dec, ties : [AwayFromZero, ToEven] } -> Dec
		round_to_try : Dec, { step : Dec, ties : [AwayFromZero, ToEven] } -> Try(Dec, [Overflow])
		round_to_i8_try : Dec -> Try(I8, [OutOfRange])
		round_to_i16_try : Dec -> Try(I16, [OutOfRange])
		round_to_i32_try : Dec -> Try(I32, [OutOfRange])
		round_to_i64_try : Dec -> Try(I64, [OutOfRange])
		round_to_i128 : Dec -> I128
		round_to_u8_try : Dec -> Try(U8, [OutOfRange])
		round_to_u16_try : Dec -> Try(U16, [OutOfRange])
		round_to_u32_try : Dec -> Try(U32, [OutOfRange])
		round_to_u64_try : Dec -> Try(U64, [OutOfRange])
		round_to_u128_try : Dec -> Try(U128, [OutOfRange])
		floor_to_i8_try : Dec -> Try(I8, [OutOfRange])
		floor_to_i16_try : Dec -> Try(I16, [OutOfRange])
		floor_to_i32_try : Dec -> Try(I32, [OutOfRange])
		floor_to_i64_try : Dec -> Try(I64, [OutOfRange])
		floor_to_i128 : Dec -> I128
		floor_to_u8_try : Dec -> Try(U8, [OutOfRange])
		floor_to_u16_try : Dec -> Try(U16, [OutOfRange])
		floor_to_u32_try : Dec -> Try(U32, [OutOfRange])
		floor_to_u64_try : Dec -> Try(U64, [OutOfRange])
		floor_to_u128_try : Dec -> Try(U128, [OutOfRange])
		ceiling_to_i8_try : Dec -> Try(I8, [OutOfRange])
		ceiling_to_i16_try : Dec -> Try(I16, [OutOfRange])
		ceiling_to_i32_try : Dec -> Try(I32, [OutOfRange])
		ceiling_to_i64_try : Dec -> Try(I64, [OutOfRange])
		ceiling_to_i128 : Dec -> I128
		ceiling_to_u8_try : Dec -> Try(U8, [OutOfRange])
		ceiling_to_u16_try : Dec -> Try(U16, [OutOfRange])
		ceiling_to_u32_try : Dec -> Try(U32, [OutOfRange])
		ceiling_to_u64_try : Dec -> Try(U64, [OutOfRange])
		ceiling_to_u128_try : Dec -> Try(U128, [OutOfRange])
		from_int_digits : List(U8) -> Try(Dec, [OutOfRange])
		from_dec_digits : (List(U8), List(U8)) -> Try(Dec, [OutOfRange])
		from_numeral : Numeral -> Try(Dec, [InvalidNumeral(Str)])
		from_str : Str -> Try(Dec, [BadNumStr])
		from_str_prefix : Str -> Try({ value : Dec, rest : Str }, [OutOfRange, NotANumber])
		from_utf8_prefix : List(U8) -> Try({ value : Dec, rest : List(U8) }, [OutOfRange, NotANumber])
		to_i8_wrap : Dec -> I8
		to_i8_try : Dec -> Try(I8, [OutOfRange])
		to_i16_wrap : Dec -> I16
		to_i16_try : Dec -> Try(I16, [OutOfRange])
		to_i32_wrap : Dec -> I32
		to_i32_try : Dec -> Try(I32, [OutOfRange])
		to_i64_wrap : Dec -> I64
		to_i64_try : Dec -> Try(I64, [OutOfRange])
		to_i128 : Dec -> I128
		to_u8_wrap : Dec -> U8
		to_u8_try : Dec -> Try(U8, [OutOfRange])
		to_u16_wrap : Dec -> U16
		to_u16_try : Dec -> Try(U16, [OutOfRange])
		to_u32_wrap : Dec -> U32
		to_u32_try : Dec -> Try(U32, [OutOfRange])
		to_u64_wrap : Dec -> U64
		to_u64_try : Dec -> Try(U64, [OutOfRange])
		to_u128_wrap : Dec -> U128
		to_u128_try : Dec -> Try(U128, [OutOfRange])
		to_f32_wrap : Dec -> F32
		to_f32_try : Dec -> Try(F32, [OutOfRange])
		to_f64 : Dec -> F64
		to_dec : Dec -> Dec
		to_dec_try : Dec -> Try(Dec, _never_fails)
		to : Dec, Dec -> Iter(Dec)
		until : Dec, Dec -> Iter(Dec)
		encode : Dec, fmt -> Try(encoded, err) where [fmt.encode_dec : fmt, Dec -> Try(encoded, err)]
		decode : src, fmt -> (Try(Dec, err), src) where [fmt.decode_dec : fmt, src -> (Try(Dec, err), src)]
	}
	F32 :: [ProvidedByCompiler].{
		parser_for : _
		encoder_for : _
		default : () -> F32
		highest : F32
		lowest : F32
		nan : F32
		infinity : F32
		e : F32
		pi : F32
		tau : F32
		to_str : F32 -> Str
		to_bits : F32 -> U32
		from_bits : U32 -> F32
		is_nan : F32 -> Bool
		is_infinite : F32 -> Bool
		is_finite : F32 -> Bool
		is_zero : F32 -> Bool
		is_float_eq : F32, F32 -> Bool
		is_approx_eq : F32, F32, { rel : F32, abs : F32 } -> Bool
		is_eq : _
		to_hash : F32, Hasher -> Hasher
		is_negative : F32 -> Bool
		is_positive : F32 -> Bool
		is_gt : F32, F32 -> Bool
		is_gte : F32, F32 -> Bool
		is_lt : F32, F32 -> Bool
		is_lte : F32, F32 -> Bool
		max : F32, F32 -> F32
		min : F32, F32 -> F32
		negate : F32 -> F32
		abs : F32 -> F32
		sqrt : F32 -> F32
		sqrt_try : F32 -> Try(F32, [SqrtOfNegative])
		pow : F32, F32 -> F32
		sin : F32 -> F32
		cos : F32 -> F32
		tan : F32 -> F32
		asin : F32 -> F32
		acos : F32 -> F32
		atan : F32 -> F32
		atan2 : { x : F32, y : F32 } -> F32
		plus : F32, F32 -> F32
		minus : F32, F32 -> F32
		times : F32, F32 -> F32
		div_by : F32, F32 -> F32
		div_trunc_by : F32, F32 -> F32
		div_floor_by : F32, F32 -> F32
		rem_by : F32, F32 -> F32
		abs_diff : F32, F32 -> F32
		round_to_i8_try : F32 -> Try(I8, [OutOfRange])
		round_to_i16_try : F32 -> Try(I16, [OutOfRange])
		round_to_i32_try : F32 -> Try(I32, [OutOfRange])
		round_to_i64_try : F32 -> Try(I64, [OutOfRange])
		round_to_i128_try : F32 -> Try(I128, [OutOfRange])
		round_to_u8_try : F32 -> Try(U8, [OutOfRange])
		round_to_u16_try : F32 -> Try(U16, [OutOfRange])
		round_to_u32_try : F32 -> Try(U32, [OutOfRange])
		round_to_u64_try : F32 -> Try(U64, [OutOfRange])
		round_to_u128_try : F32 -> Try(U128, [OutOfRange])
		floor_to_i8_try : F32 -> Try(I8, [OutOfRange])
		floor_to_i16_try : F32 -> Try(I16, [OutOfRange])
		floor_to_i32_try : F32 -> Try(I32, [OutOfRange])
		floor_to_i64_try : F32 -> Try(I64, [OutOfRange])
		floor_to_i128_try : F32 -> Try(I128, [OutOfRange])
		floor_to_u8_try : F32 -> Try(U8, [OutOfRange])
		floor_to_u16_try : F32 -> Try(U16, [OutOfRange])
		floor_to_u32_try : F32 -> Try(U32, [OutOfRange])
		floor_to_u64_try : F32 -> Try(U64, [OutOfRange])
		floor_to_u128_try : F32 -> Try(U128, [OutOfRange])
		ceiling_to_i8_try : F32 -> Try(I8, [OutOfRange])
		ceiling_to_i16_try : F32 -> Try(I16, [OutOfRange])
		ceiling_to_i32_try : F32 -> Try(I32, [OutOfRange])
		ceiling_to_i64_try : F32 -> Try(I64, [OutOfRange])
		ceiling_to_i128_try : F32 -> Try(I128, [OutOfRange])
		ceiling_to_u8_try : F32 -> Try(U8, [OutOfRange])
		ceiling_to_u16_try : F32 -> Try(U16, [OutOfRange])
		ceiling_to_u32_try : F32 -> Try(U32, [OutOfRange])
		ceiling_to_u64_try : F32 -> Try(U64, [OutOfRange])
		ceiling_to_u128_try : F32 -> Try(U128, [OutOfRange])
		from_int_digits : List(U8) -> Try(F32, [OutOfRange])
		from_dec_digits : (List(U8), List(U8)) -> Try(F32, [OutOfRange])
		from_numeral : Numeral -> Try(F32, [InvalidNumeral(Str)])
		range_len_if_known : F32, F32, F32, [Exclusive, Inclusive] -> Try(U64, [Unknown])
		range_iter : F32, F32, F32, [Exclusive, Inclusive], [To, From], Try(U64, [Unknown]) -> Iter(F32)
		range_exclusive_to : F32, F32 -> Range(F32)
		range_inclusive_to : F32, F32 -> Range(F32)
		from_str : Str -> Try(F32, [BadNumStr])
		from_str_prefix : Str -> Try({ value : F32, rest : Str }, [OutOfRange, NotANumber])
		from_utf8_prefix : List(U8) -> Try({ value : F32, rest : List(U8) }, [OutOfRange, NotANumber])
		to_i8_wrap : F32 -> I8
		to_i8_try : F32 -> Try(I8, [OutOfRange])
		to_i16_wrap : F32 -> I16
		to_i16_try : F32 -> Try(I16, [OutOfRange])
		to_i32_wrap : F32 -> I32
		to_i32_try : F32 -> Try(I32, [OutOfRange])
		to_i64_wrap : F32 -> I64
		to_i64_try : F32 -> Try(I64, [OutOfRange])
		to_i128_wrap : F32 -> I128
		to_i128_try : F32 -> Try(I128, [OutOfRange])
		to_u8_wrap : F32 -> U8
		to_u8_try : F32 -> Try(U8, [OutOfRange])
		to_u16_wrap : F32 -> U16
		to_u16_try : F32 -> Try(U16, [OutOfRange])
		to_u32_wrap : F32 -> U32
		to_u32_try : F32 -> Try(U32, [OutOfRange])
		to_u64_wrap : F32 -> U64
		to_u64_try : F32 -> Try(U64, [OutOfRange])
		to_u128_wrap : F32 -> U128
		to_u128_try : F32 -> Try(U128, [OutOfRange])
		to_f32 : F32 -> F32
		to_f32_wrap : F32 -> F32
		to_f32_try : F32 -> Try(F32, _never_fails)
		to_f64 : F32 -> F64
		encode : F32, fmt -> Try(encoded, err) where [fmt.encode_f32 : fmt, F32 -> Try(encoded, err)]
		decode : src, fmt -> (Try(F32, err), src) where [fmt.decode_f32 : fmt, src -> (Try(F32, err), src)]
	}
	F64 :: [ProvidedByCompiler].{
		parser_for : _
		encoder_for : _
		default : () -> F64
		highest : F64
		lowest : F64
		nan : F64
		infinity : F64
		e : F64
		pi : F64
		tau : F64
		to_str : F64 -> Str
		to_bits : F64 -> U64
		from_bits : U64 -> F64
		is_nan : F64 -> Bool
		is_infinite : F64 -> Bool
		is_finite : F64 -> Bool
		is_zero : F64 -> Bool
		is_float_eq : F64, F64 -> Bool
		is_approx_eq : F64, F64, { rel : F64, abs : F64 } -> Bool
		is_eq : _
		to_hash : F64, Hasher -> Hasher
		is_negative : F64 -> Bool
		is_positive : F64 -> Bool
		is_gt : F64, F64 -> Bool
		is_gte : F64, F64 -> Bool
		is_lt : F64, F64 -> Bool
		is_lte : F64, F64 -> Bool
		max : F64, F64 -> F64
		min : F64, F64 -> F64
		negate : F64 -> F64
		abs : F64 -> F64
		sqrt : F64 -> F64
		sqrt_try : F64 -> Try(F64, [SqrtOfNegative])
		pow : F64, F64 -> F64
		sin : F64 -> F64
		cos : F64 -> F64
		tan : F64 -> F64
		asin : F64 -> F64
		acos : F64 -> F64
		atan : F64 -> F64
		atan2 : { x : F64, y : F64 } -> F64
		plus : F64, F64 -> F64
		minus : F64, F64 -> F64
		times : F64, F64 -> F64
		div_by : F64, F64 -> F64
		div_trunc_by : F64, F64 -> F64
		div_floor_by : F64, F64 -> F64
		rem_by : F64, F64 -> F64
		abs_diff : F64, F64 -> F64
		round_to_i8_try : F64 -> Try(I8, [OutOfRange])
		round_to_i16_try : F64 -> Try(I16, [OutOfRange])
		round_to_i32_try : F64 -> Try(I32, [OutOfRange])
		round_to_i64_try : F64 -> Try(I64, [OutOfRange])
		round_to_i128_try : F64 -> Try(I128, [OutOfRange])
		round_to_u8_try : F64 -> Try(U8, [OutOfRange])
		round_to_u16_try : F64 -> Try(U16, [OutOfRange])
		round_to_u32_try : F64 -> Try(U32, [OutOfRange])
		round_to_u64_try : F64 -> Try(U64, [OutOfRange])
		round_to_u128_try : F64 -> Try(U128, [OutOfRange])
		floor_to_i8_try : F64 -> Try(I8, [OutOfRange])
		floor_to_i16_try : F64 -> Try(I16, [OutOfRange])
		floor_to_i32_try : F64 -> Try(I32, [OutOfRange])
		floor_to_i64_try : F64 -> Try(I64, [OutOfRange])
		floor_to_i128_try : F64 -> Try(I128, [OutOfRange])
		floor_to_u8_try : F64 -> Try(U8, [OutOfRange])
		floor_to_u16_try : F64 -> Try(U16, [OutOfRange])
		floor_to_u32_try : F64 -> Try(U32, [OutOfRange])
		floor_to_u64_try : F64 -> Try(U64, [OutOfRange])
		floor_to_u128_try : F64 -> Try(U128, [OutOfRange])
		ceiling_to_i8_try : F64 -> Try(I8, [OutOfRange])
		ceiling_to_i16_try : F64 -> Try(I16, [OutOfRange])
		ceiling_to_i32_try : F64 -> Try(I32, [OutOfRange])
		ceiling_to_i64_try : F64 -> Try(I64, [OutOfRange])
		ceiling_to_i128_try : F64 -> Try(I128, [OutOfRange])
		ceiling_to_u8_try : F64 -> Try(U8, [OutOfRange])
		ceiling_to_u16_try : F64 -> Try(U16, [OutOfRange])
		ceiling_to_u32_try : F64 -> Try(U32, [OutOfRange])
		ceiling_to_u64_try : F64 -> Try(U64, [OutOfRange])
		ceiling_to_u128_try : F64 -> Try(U128, [OutOfRange])
		from_int_digits : List(U8) -> Try(F64, [OutOfRange])
		from_dec_digits : (List(U8), List(U8)) -> Try(F64, [OutOfRange])
		from_numeral : Numeral -> Try(F64, [InvalidNumeral(Str)])
		range_len_if_known : F64, F64, F64, [Exclusive, Inclusive] -> Try(U64, [Unknown])
		range_iter : F64, F64, F64, [Exclusive, Inclusive], [To, From], Try(U64, [Unknown]) -> Iter(F64)
		range_exclusive_to : F64, F64 -> Range(F64)
		range_inclusive_to : F64, F64 -> Range(F64)
		from_str : Str -> Try(F64, [BadNumStr])
		from_str_prefix : Str -> Try({ value : F64, rest : Str }, [OutOfRange, NotANumber])
		from_utf8_prefix : List(U8) -> Try({ value : F64, rest : List(U8) }, [OutOfRange, NotANumber])
		to_i8_wrap : F64 -> I8
		to_i8_try : F64 -> Try(I8, [OutOfRange])
		to_i16_wrap : F64 -> I16
		to_i16_try : F64 -> Try(I16, [OutOfRange])
		to_i32_wrap : F64 -> I32
		to_i32_try : F64 -> Try(I32, [OutOfRange])
		to_i64_wrap : F64 -> I64
		to_i64_try : F64 -> Try(I64, [OutOfRange])
		to_i128_wrap : F64 -> I128
		to_i128_try : F64 -> Try(I128, [OutOfRange])
		to_u8_wrap : F64 -> U8
		to_u8_try : F64 -> Try(U8, [OutOfRange])
		to_u16_wrap : F64 -> U16
		to_u16_try : F64 -> Try(U16, [OutOfRange])
		to_u32_wrap : F64 -> U32
		to_u32_try : F64 -> Try(U32, [OutOfRange])
		to_u64_wrap : F64 -> U64
		to_u64_try : F64 -> Try(U64, [OutOfRange])
		to_u128_wrap : F64 -> U128
		to_u128_try : F64 -> Try(U128, [OutOfRange])
		to_f32_wrap : F64 -> F32
		to_f32_try : F64 -> Try(F32, [OutOfRange])
		to_f64 : F64 -> F64
		to_f64_wrap : F64 -> F64
		to_f64_try : F64 -> Try(F64, _never_fails)
		encode : F64, fmt -> Try(encoded, err) where [fmt.encode_f64 : fmt, F64 -> Try(encoded, err)]
		decode : src, fmt -> (Try(F64, err), src) where [fmt.decode_f64 : fmt, src -> (Try(F64, err), src)]
	}
	U8x16 :: [ProvidedByCompiler].{
		default : () -> U8x16
		splat : U8 -> U8x16
		from_list : List(U8) -> Try(U8x16, [WrongLength])
		to_list : U8x16 -> List(U8)
		is_eq : U8x16, U8x16 -> Bool
		to_hash : U8x16, Hasher -> Hasher
		to_inspect : U8x16 -> Str
		to_u128_bits : U8x16 -> U128
		from_u128_bits : U128 -> U8x16
		to_i8x16_bits : U8x16 -> I8x16
		to_u16x8_bits : U8x16 -> U16x8
		to_i16x8_bits : U8x16 -> I16x8
		to_u32x4_bits : U8x16 -> U32x4
		to_i32x4_bits : U8x16 -> I32x4
		to_u64x2_bits : U8x16 -> U64x2
		to_i64x2_bits : U8x16 -> I64x2
		plus_wrap : U8x16, U8x16 -> U8x16
		minus_wrap : U8x16, U8x16 -> U8x16
		plus_saturated : U8x16, U8x16 -> U8x16
		minus_saturated : U8x16, U8x16 -> U8x16
		min : U8x16, U8x16 -> U8x16
		max : U8x16, U8x16 -> U8x16
		abs_diff : U8x16, U8x16 -> U8x16
		avg_rounded : U8x16, U8x16 -> U8x16
		bitwise_and : U8x16, U8x16 -> U8x16
		bitwise_or : U8x16, U8x16 -> U8x16
		bitwise_xor : U8x16, U8x16 -> U8x16
		bitwise_not : U8x16 -> U8x16
		bit_select : U8x16, U8x16, U8x16 -> U8x16
		eq_lanes : U8x16, U8x16 -> U8x16
		gt_lanes : U8x16, U8x16 -> U8x16
		lt_lanes : U8x16, U8x16 -> U8x16
		gte_lanes : U8x16, U8x16 -> U8x16
		lte_lanes : U8x16, U8x16 -> U8x16
		to_bitmask : U8x16 -> U16
		any_lanes_set : U8x16 -> Bool
		all_lanes_set : U8x16 -> Bool
		shl_wrap : U8x16, U8 -> U8x16
		shr_wrap : U8x16, U8 -> U8x16
		shr_zf_wrap : U8x16, U8 -> U8x16
		get_lane : U8x16, U64 -> U8
		with_lane : U8x16, U64, U8 -> U8x16
		broadcast_lane : U8x16, U64 -> U8x16
		interleave_lo : U8x16, U8x16 -> U8x16
		interleave_hi : U8x16, U8x16 -> U8x16
		even_lanes : U8x16, U8x16 -> U8x16
		odd_lanes : U8x16, U8x16 -> U8x16
		reverse_lanes : U8x16 -> U8x16
		concat_shift_bytes : U8x16, U8x16, U8 -> U8x16
		table_lookup : U8x16, U8x16 -> U8x16
		to_u16x8_lo : U8x16 -> U16x8
		to_u16x8_hi : U8x16 -> U16x8
		pairwise_plus_to_u16x8 : U8x16 -> U16x8
		times_wide_lo : U8x16, U8x16 -> U16x8
		times_wide_hi : U8x16, U8x16 -> U16x8
		dot_pairs_saturated : U8x16, I8x16 -> I16x8
		sums_of_abs_diffs : U8x16, U8x16 -> U64x2
		sum_lanes : U8x16 -> U32
		load : List(U8), U64 -> Try(U8x16, [OutOfBounds])
		store : U8x16, List(U8), U64 -> Try(List(U8), [OutOfBounds])
		append_to : U8x16, List(U8) -> List(U8)
		iter_list : List(U8) -> { chunks : Iter(U8x16), tail : List(U8) }
	}
	I8x16 :: [ProvidedByCompiler].{
		default : () -> I8x16
		splat : I8 -> I8x16
		from_list : List(I8) -> Try(I8x16, [WrongLength])
		to_list : I8x16 -> List(I8)
		is_eq : I8x16, I8x16 -> Bool
		to_hash : I8x16, Hasher -> Hasher
		to_inspect : I8x16 -> Str
		to_u128_bits : I8x16 -> U128
		from_u128_bits : U128 -> I8x16
		to_u8x16_bits : I8x16 -> U8x16
		to_u16x8_bits : I8x16 -> U16x8
		to_i16x8_bits : I8x16 -> I16x8
		to_u32x4_bits : I8x16 -> U32x4
		to_i32x4_bits : I8x16 -> I32x4
		to_u64x2_bits : I8x16 -> U64x2
		to_i64x2_bits : I8x16 -> I64x2
		plus_wrap : I8x16, I8x16 -> I8x16
		minus_wrap : I8x16, I8x16 -> I8x16
		plus_saturated : I8x16, I8x16 -> I8x16
		minus_saturated : I8x16, I8x16 -> I8x16
		negate_wrap : I8x16 -> I8x16
		abs_wrap : I8x16 -> I8x16
		min : I8x16, I8x16 -> I8x16
		max : I8x16, I8x16 -> I8x16
		bitwise_and : I8x16, I8x16 -> I8x16
		bitwise_or : I8x16, I8x16 -> I8x16
		bitwise_xor : I8x16, I8x16 -> I8x16
		bitwise_not : I8x16 -> I8x16
		bit_select : I8x16, I8x16, I8x16 -> I8x16
		eq_lanes : I8x16, I8x16 -> I8x16
		gt_lanes : I8x16, I8x16 -> I8x16
		lt_lanes : I8x16, I8x16 -> I8x16
		gte_lanes : I8x16, I8x16 -> I8x16
		lte_lanes : I8x16, I8x16 -> I8x16
		to_bitmask : I8x16 -> U16
		any_lanes_set : I8x16 -> Bool
		all_lanes_set : I8x16 -> Bool
		shl_wrap : I8x16, U8 -> I8x16
		shr_zf_wrap : I8x16, U8 -> I8x16
		shr_wrap : I8x16, U8 -> I8x16
		get_lane : I8x16, U64 -> I8
		with_lane : I8x16, U64, I8 -> I8x16
		broadcast_lane : I8x16, U64 -> I8x16
		interleave_lo : I8x16, I8x16 -> I8x16
		interleave_hi : I8x16, I8x16 -> I8x16
		even_lanes : I8x16, I8x16 -> I8x16
		odd_lanes : I8x16, I8x16 -> I8x16
		reverse_lanes : I8x16 -> I8x16
		to_i16x8_lo : I8x16 -> I16x8
		to_i16x8_hi : I8x16 -> I16x8
		pairwise_plus_to_i16x8 : I8x16 -> I16x8
		times_wide_lo : I8x16, I8x16 -> I16x8
		times_wide_hi : I8x16, I8x16 -> I16x8
		sum_lanes : I8x16 -> I32
		load : List(U8), U64 -> Try(I8x16, [OutOfBounds])
		store : I8x16, List(U8), U64 -> Try(List(U8), [OutOfBounds])
		append_to : I8x16, List(U8) -> List(U8)
	}
	U16x8 :: [ProvidedByCompiler].{
		default : () -> U16x8
		splat : U16 -> U16x8
		from_list : List(U16) -> Try(U16x8, [WrongLength])
		to_list : U16x8 -> List(U16)
		is_eq : U16x8, U16x8 -> Bool
		to_hash : U16x8, Hasher -> Hasher
		to_inspect : U16x8 -> Str
		to_u128_bits : U16x8 -> U128
		from_u128_bits : U128 -> U16x8
		to_u8x16_bits : U16x8 -> U8x16
		to_i8x16_bits : U16x8 -> I8x16
		to_i16x8_bits : U16x8 -> I16x8
		to_u32x4_bits : U16x8 -> U32x4
		to_i32x4_bits : U16x8 -> I32x4
		to_u64x2_bits : U16x8 -> U64x2
		to_i64x2_bits : U16x8 -> I64x2
		plus_wrap : U16x8, U16x8 -> U16x8
		minus_wrap : U16x8, U16x8 -> U16x8
		plus_saturated : U16x8, U16x8 -> U16x8
		minus_saturated : U16x8, U16x8 -> U16x8
		min : U16x8, U16x8 -> U16x8
		max : U16x8, U16x8 -> U16x8
		abs_diff : U16x8, U16x8 -> U16x8
		avg_rounded : U16x8, U16x8 -> U16x8
		times_wrap : U16x8, U16x8 -> U16x8
		times_high : U16x8, U16x8 -> U16x8
		bitwise_and : U16x8, U16x8 -> U16x8
		bitwise_or : U16x8, U16x8 -> U16x8
		bitwise_xor : U16x8, U16x8 -> U16x8
		bitwise_not : U16x8 -> U16x8
		bit_select : U16x8, U16x8, U16x8 -> U16x8
		eq_lanes : U16x8, U16x8 -> U16x8
		gt_lanes : U16x8, U16x8 -> U16x8
		lt_lanes : U16x8, U16x8 -> U16x8
		gte_lanes : U16x8, U16x8 -> U16x8
		lte_lanes : U16x8, U16x8 -> U16x8
		to_bitmask : U16x8 -> U8
		any_lanes_set : U16x8 -> Bool
		all_lanes_set : U16x8 -> Bool
		shl_wrap : U16x8, U8 -> U16x8
		shr_wrap : U16x8, U8 -> U16x8
		shr_zf_wrap : U16x8, U8 -> U16x8
		get_lane : U16x8, U64 -> U16
		with_lane : U16x8, U64, U16 -> U16x8
		broadcast_lane : U16x8, U64 -> U16x8
		interleave_lo : U16x8, U16x8 -> U16x8
		interleave_hi : U16x8, U16x8 -> U16x8
		even_lanes : U16x8, U16x8 -> U16x8
		odd_lanes : U16x8, U16x8 -> U16x8
		reverse_lanes : U16x8 -> U16x8
		to_u32x4_lo : U16x8 -> U32x4
		to_u32x4_hi : U16x8 -> U32x4
		pairwise_plus_to_u32x4 : U16x8 -> U32x4
		times_wide_lo : U16x8, U16x8 -> U32x4
		times_wide_hi : U16x8, U16x8 -> U32x4
		narrow_to_u8x16_wrap : U16x8, U16x8 -> U8x16
		narrow_to_u8x16_saturated : U16x8, U16x8 -> U8x16
		sum_lanes : U16x8 -> U32
		load : List(U8), U64 -> Try(U16x8, [OutOfBounds])
		load_units : List(U16), U64 -> Try(U16x8, [OutOfBounds])
		store : U16x8, List(U8), U64 -> Try(List(U8), [OutOfBounds])
		append_to : U16x8, List(U8) -> List(U8)
	}
	I16x8 :: [ProvidedByCompiler].{
		default : () -> I16x8
		splat : I16 -> I16x8
		from_list : List(I16) -> Try(I16x8, [WrongLength])
		to_list : I16x8 -> List(I16)
		is_eq : I16x8, I16x8 -> Bool
		to_hash : I16x8, Hasher -> Hasher
		to_inspect : I16x8 -> Str
		to_u128_bits : I16x8 -> U128
		from_u128_bits : U128 -> I16x8
		to_u8x16_bits : I16x8 -> U8x16
		to_i8x16_bits : I16x8 -> I8x16
		to_u16x8_bits : I16x8 -> U16x8
		to_u32x4_bits : I16x8 -> U32x4
		to_i32x4_bits : I16x8 -> I32x4
		to_u64x2_bits : I16x8 -> U64x2
		to_i64x2_bits : I16x8 -> I64x2
		plus_wrap : I16x8, I16x8 -> I16x8
		minus_wrap : I16x8, I16x8 -> I16x8
		plus_saturated : I16x8, I16x8 -> I16x8
		minus_saturated : I16x8, I16x8 -> I16x8
		negate_wrap : I16x8 -> I16x8
		abs_wrap : I16x8 -> I16x8
		min : I16x8, I16x8 -> I16x8
		max : I16x8, I16x8 -> I16x8
		times_wrap : I16x8, I16x8 -> I16x8
		times_high : I16x8, I16x8 -> I16x8
		times_fixed_q15_saturated : I16x8, I16x8 -> I16x8
		dot_pairs : I16x8, I16x8 -> I32x4
		bitwise_and : I16x8, I16x8 -> I16x8
		bitwise_or : I16x8, I16x8 -> I16x8
		bitwise_xor : I16x8, I16x8 -> I16x8
		bitwise_not : I16x8 -> I16x8
		bit_select : I16x8, I16x8, I16x8 -> I16x8
		eq_lanes : I16x8, I16x8 -> I16x8
		gt_lanes : I16x8, I16x8 -> I16x8
		lt_lanes : I16x8, I16x8 -> I16x8
		gte_lanes : I16x8, I16x8 -> I16x8
		lte_lanes : I16x8, I16x8 -> I16x8
		to_bitmask : I16x8 -> U8
		any_lanes_set : I16x8 -> Bool
		all_lanes_set : I16x8 -> Bool
		shl_wrap : I16x8, U8 -> I16x8
		shr_wrap : I16x8, U8 -> I16x8
		shr_zf_wrap : I16x8, U8 -> I16x8
		shift_right_rounded_by : I16x8, U8 -> I16x8
		narrow_to_i8x16_saturated : I16x8, I16x8 -> I8x16
		narrow_to_u8x16_saturated : I16x8, I16x8 -> U8x16
		to_i32x4_lo : I16x8 -> I32x4
		to_i32x4_hi : I16x8 -> I32x4
		pairwise_plus_to_i32x4 : I16x8 -> I32x4
		times_wide_lo : I16x8, I16x8 -> I32x4
		times_wide_hi : I16x8, I16x8 -> I32x4
		sum_lanes : I16x8 -> I32
		get_lane : I16x8, U64 -> I16
		with_lane : I16x8, U64, I16 -> I16x8
		broadcast_lane : I16x8, U64 -> I16x8
		interleave_lo : I16x8, I16x8 -> I16x8
		interleave_hi : I16x8, I16x8 -> I16x8
		even_lanes : I16x8, I16x8 -> I16x8
		odd_lanes : I16x8, I16x8 -> I16x8
		reverse_lanes : I16x8 -> I16x8
		load : List(U8), U64 -> Try(I16x8, [OutOfBounds])
		store : I16x8, List(U8), U64 -> Try(List(U8), [OutOfBounds])
		append_to : I16x8, List(U8) -> List(U8)
	}
	U32x4 :: [ProvidedByCompiler].{
		default : () -> U32x4
		splat : U32 -> U32x4
		from_list : List(U32) -> Try(U32x4, [WrongLength])
		to_list : U32x4 -> List(U32)
		is_eq : U32x4, U32x4 -> Bool
		to_hash : U32x4, Hasher -> Hasher
		to_inspect : U32x4 -> Str
		to_u128_bits : U32x4 -> U128
		from_u128_bits : U128 -> U32x4
		to_u8x16_bits : U32x4 -> U8x16
		to_i8x16_bits : U32x4 -> I8x16
		to_u16x8_bits : U32x4 -> U16x8
		to_i16x8_bits : U32x4 -> I16x8
		to_i32x4_bits : U32x4 -> I32x4
		to_u64x2_bits : U32x4 -> U64x2
		to_i64x2_bits : U32x4 -> I64x2
		plus_wrap : U32x4, U32x4 -> U32x4
		minus_wrap : U32x4, U32x4 -> U32x4
		min : U32x4, U32x4 -> U32x4
		max : U32x4, U32x4 -> U32x4
		times_wrap : U32x4, U32x4 -> U32x4
		times_wide_lo : U32x4, U32x4 -> U64x2
		times_wide_hi : U32x4, U32x4 -> U64x2
		bitwise_and : U32x4, U32x4 -> U32x4
		bitwise_or : U32x4, U32x4 -> U32x4
		bitwise_xor : U32x4, U32x4 -> U32x4
		bitwise_not : U32x4 -> U32x4
		bit_select : U32x4, U32x4, U32x4 -> U32x4
		eq_lanes : U32x4, U32x4 -> U32x4
		gt_lanes : U32x4, U32x4 -> U32x4
		lt_lanes : U32x4, U32x4 -> U32x4
		gte_lanes : U32x4, U32x4 -> U32x4
		lte_lanes : U32x4, U32x4 -> U32x4
		to_bitmask : U32x4 -> U8
		any_lanes_set : U32x4 -> Bool
		all_lanes_set : U32x4 -> Bool
		shl_wrap : U32x4, U8 -> U32x4
		shr_wrap : U32x4, U8 -> U32x4
		shr_zf_wrap : U32x4, U8 -> U32x4
		get_lane : U32x4, U64 -> U32
		with_lane : U32x4, U64, U32 -> U32x4
		broadcast_lane : U32x4, U64 -> U32x4
		interleave_lo : U32x4, U32x4 -> U32x4
		interleave_hi : U32x4, U32x4 -> U32x4
		even_lanes : U32x4, U32x4 -> U32x4
		odd_lanes : U32x4, U32x4 -> U32x4
		reverse_lanes : U32x4 -> U32x4
		to_u64x2_lo : U32x4 -> U64x2
		to_u64x2_hi : U32x4 -> U64x2
		narrow_to_u16x8_wrap : U32x4, U32x4 -> U16x8
		narrow_to_u16x8_saturated : U32x4, U32x4 -> U16x8
		sum_lanes : U32x4 -> U64
		load : List(U8), U64 -> Try(U32x4, [OutOfBounds])
		load_units : List(U32), U64 -> Try(U32x4, [OutOfBounds])
		store : U32x4, List(U8), U64 -> Try(List(U8), [OutOfBounds])
		append_to : U32x4, List(U8) -> List(U8)
	}
	I32x4 :: [ProvidedByCompiler].{
		default : () -> I32x4
		splat : I32 -> I32x4
		from_list : List(I32) -> Try(I32x4, [WrongLength])
		to_list : I32x4 -> List(I32)
		is_eq : I32x4, I32x4 -> Bool
		to_hash : I32x4, Hasher -> Hasher
		to_inspect : I32x4 -> Str
		to_u128_bits : I32x4 -> U128
		from_u128_bits : U128 -> I32x4
		to_u8x16_bits : I32x4 -> U8x16
		to_i8x16_bits : I32x4 -> I8x16
		to_u16x8_bits : I32x4 -> U16x8
		to_i16x8_bits : I32x4 -> I16x8
		to_u32x4_bits : I32x4 -> U32x4
		to_u64x2_bits : I32x4 -> U64x2
		to_i64x2_bits : I32x4 -> I64x2
		plus_wrap : I32x4, I32x4 -> I32x4
		minus_wrap : I32x4, I32x4 -> I32x4
		negate_wrap : I32x4 -> I32x4
		abs_wrap : I32x4 -> I32x4
		min : I32x4, I32x4 -> I32x4
		max : I32x4, I32x4 -> I32x4
		times_wrap : I32x4, I32x4 -> I32x4
		times_wide_lo : I32x4, I32x4 -> I64x2
		times_wide_hi : I32x4, I32x4 -> I64x2
		bitwise_and : I32x4, I32x4 -> I32x4
		bitwise_or : I32x4, I32x4 -> I32x4
		bitwise_xor : I32x4, I32x4 -> I32x4
		bitwise_not : I32x4 -> I32x4
		bit_select : I32x4, I32x4, I32x4 -> I32x4
		eq_lanes : I32x4, I32x4 -> I32x4
		gt_lanes : I32x4, I32x4 -> I32x4
		lt_lanes : I32x4, I32x4 -> I32x4
		gte_lanes : I32x4, I32x4 -> I32x4
		lte_lanes : I32x4, I32x4 -> I32x4
		to_bitmask : I32x4 -> U8
		any_lanes_set : I32x4 -> Bool
		all_lanes_set : I32x4 -> Bool
		shl_wrap : I32x4, U8 -> I32x4
		shr_wrap : I32x4, U8 -> I32x4
		shr_zf_wrap : I32x4, U8 -> I32x4
		shift_right_rounded_by : I32x4, U8 -> I32x4
		narrow_to_i16x8_saturated : I32x4, I32x4 -> I16x8
		narrow_to_u16x8_saturated : I32x4, I32x4 -> U16x8
		to_i64x2_lo : I32x4 -> I64x2
		to_i64x2_hi : I32x4 -> I64x2
		sum_lanes : I32x4 -> I64
		get_lane : I32x4, U64 -> I32
		with_lane : I32x4, U64, I32 -> I32x4
		broadcast_lane : I32x4, U64 -> I32x4
		interleave_lo : I32x4, I32x4 -> I32x4
		interleave_hi : I32x4, I32x4 -> I32x4
		even_lanes : I32x4, I32x4 -> I32x4
		odd_lanes : I32x4, I32x4 -> I32x4
		reverse_lanes : I32x4 -> I32x4
		load : List(U8), U64 -> Try(I32x4, [OutOfBounds])
		store : I32x4, List(U8), U64 -> Try(List(U8), [OutOfBounds])
		append_to : I32x4, List(U8) -> List(U8)
	}
	U64x2 :: [ProvidedByCompiler].{
		default : () -> U64x2
		splat : U64 -> U64x2
		from_list : List(U64) -> Try(U64x2, [WrongLength])
		to_list : U64x2 -> List(U64)
		is_eq : U64x2, U64x2 -> Bool
		to_hash : U64x2, Hasher -> Hasher
		to_inspect : U64x2 -> Str
		to_u128_bits : U64x2 -> U128
		from_u128_bits : U128 -> U64x2
		to_u8x16_bits : U64x2 -> U8x16
		to_i8x16_bits : U64x2 -> I8x16
		to_u16x8_bits : U64x2 -> U16x8
		to_i16x8_bits : U64x2 -> I16x8
		to_u32x4_bits : U64x2 -> U32x4
		to_i32x4_bits : U64x2 -> I32x4
		to_i64x2_bits : U64x2 -> I64x2
		plus_wrap : U64x2, U64x2 -> U64x2
		minus_wrap : U64x2, U64x2 -> U64x2
		bitwise_and : U64x2, U64x2 -> U64x2
		bitwise_or : U64x2, U64x2 -> U64x2
		bitwise_xor : U64x2, U64x2 -> U64x2
		bitwise_not : U64x2 -> U64x2
		bit_select : U64x2, U64x2, U64x2 -> U64x2
		eq_lanes : U64x2, U64x2 -> U64x2
		to_bitmask : U64x2 -> U8
		any_lanes_set : U64x2 -> Bool
		all_lanes_set : U64x2 -> Bool
		shl_wrap : U64x2, U8 -> U64x2
		shr_wrap : U64x2, U8 -> U64x2
		shr_zf_wrap : U64x2, U8 -> U64x2
		get_lane : U64x2, U64 -> U64
		with_lane : U64x2, U64, U64 -> U64x2
		broadcast_lane : U64x2, U64 -> U64x2
		interleave_lo : U64x2, U64x2 -> U64x2
		interleave_hi : U64x2, U64x2 -> U64x2
		reverse_lanes : U64x2 -> U64x2
		narrow_to_u32x4_wrap : U64x2, U64x2 -> U32x4
		sum_lanes_wrap : U64x2 -> U64
		carryless_times_lo : U64x2, U64x2 -> U64x2
		carryless_times_hi : U64x2, U64x2 -> U64x2
		load : List(U8), U64 -> Try(U64x2, [OutOfBounds])
		store : U64x2, List(U8), U64 -> Try(List(U8), [OutOfBounds])
		append_to : U64x2, List(U8) -> List(U8)
	}
	I64x2 :: [ProvidedByCompiler].{
		default : () -> I64x2
		splat : I64 -> I64x2
		from_list : List(I64) -> Try(I64x2, [WrongLength])
		to_list : I64x2 -> List(I64)
		is_eq : I64x2, I64x2 -> Bool
		to_hash : I64x2, Hasher -> Hasher
		to_inspect : I64x2 -> Str
		to_u128_bits : I64x2 -> U128
		from_u128_bits : U128 -> I64x2
		to_u8x16_bits : I64x2 -> U8x16
		to_i8x16_bits : I64x2 -> I8x16
		to_u16x8_bits : I64x2 -> U16x8
		to_i16x8_bits : I64x2 -> I16x8
		to_u32x4_bits : I64x2 -> U32x4
		to_i32x4_bits : I64x2 -> I32x4
		to_u64x2_bits : I64x2 -> U64x2
		plus_wrap : I64x2, I64x2 -> I64x2
		minus_wrap : I64x2, I64x2 -> I64x2
		negate_wrap : I64x2 -> I64x2
		bitwise_and : I64x2, I64x2 -> I64x2
		bitwise_or : I64x2, I64x2 -> I64x2
		bitwise_xor : I64x2, I64x2 -> I64x2
		bitwise_not : I64x2 -> I64x2
		bit_select : I64x2, I64x2, I64x2 -> I64x2
		eq_lanes : I64x2, I64x2 -> I64x2
		gt_lanes : I64x2, I64x2 -> I64x2
		lt_lanes : I64x2, I64x2 -> I64x2
		gte_lanes : I64x2, I64x2 -> I64x2
		lte_lanes : I64x2, I64x2 -> I64x2
		to_bitmask : I64x2 -> U8
		any_lanes_set : I64x2 -> Bool
		all_lanes_set : I64x2 -> Bool
		shl_wrap : I64x2, U8 -> I64x2
		shr_wrap : I64x2, U8 -> I64x2
		shr_zf_wrap : I64x2, U8 -> I64x2
		get_lane : I64x2, U64 -> I64
		with_lane : I64x2, U64, I64 -> I64x2
		broadcast_lane : I64x2, U64 -> I64x2
		interleave_lo : I64x2, I64x2 -> I64x2
		interleave_hi : I64x2, I64x2 -> I64x2
		reverse_lanes : I64x2 -> I64x2
		sum_lanes_wrap : I64x2 -> I64
		load : List(U8), U64 -> Try(I64x2, [OutOfBounds])
		store : I64x2, List(U8), U64 -> Try(List(U8), [OutOfBounds])
		append_to : I64x2, List(U8) -> List(U8)
	}
}
StrUtf8Problem := [ InvalidStartByte, UnexpectedEndOfSequence, ExpectedContinuation, OverlongEncoding, CodepointTooLarge, EncodesSurrogateHalf, ].{
	is_eq : Str.Utf8Problem, Str.Utf8Problem -> Bool
}
StrUtf16Problem := [UnpairedHighSurrogate, UnpairedLowSurrogate, UnexpectedEndOfSequence].{
	is_eq : Str.Utf16Problem, Str.Utf16Problem -> Bool
}
StrUtf32Problem := [CodePointTooLarge, SurrogateCodePoint, UnexpectedEndOfSequence].{
	is_eq : Str.Utf32Problem, Str.Utf32Problem -> Bool
}
ScannedJsonString : { after : Str, body : [NoEscapes(Str), HasEscapes(Str)] }
Dec : Num.Dec
F32 : Num.F32
F64 : Num.F64
I128 : Num.I128
I16 : Num.I16
I16x8 : Num.I16x8
I32 : Num.I32
I32x4 : Num.I32x4
I64 : Num.I64
I64x2 : Num.I64x2
I8 : Num.I8
I8x16 : Num.I8x16
Json : Encoding.Json
Numeral : Num.Numeral
Range : Num.Range
U128 : Num.U128
U16 : Num.U16
U16x8 : Num.U16x8
U32 : Num.U32
U32x4 : Num.U32x4
U64 : Num.U64
U64x2 : Num.U64x2
U8 : Num.U8
U8x16 : Num.U8x16
Utf16Problem : Str.Utf16Problem
Utf32Problem : Str.Utf32Problem
Utf8Problem : Str.Utf8Problem
