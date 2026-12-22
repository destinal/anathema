// Protocol requirements that native Swift calls in a translated program with values that may need converting (aot_swhook.c).
// m27aot (swiftdoors.rs) reads this file too: one S(...) a line, matched by the requirement descriptor's name.
//   requirement, protocol, self (b borrowed or consumed, m inout, - a static one), arguments, result
// Arguments, in register order: '.' one register that needs nothing, 'S' the address of a Self, 'A' the address of an
// associated type's value, 'I' the same, inout. Result: 'S', 'A' or '-' (nothing indirect). The associated type is one per line.
// After the arguments come Self's metadata and the witness table (Swift's convention for witnesses).
S("$s7SwiftUI4ViewP4body4BodyQzvgTq", "7SwiftUI4View", 'b', "", 'A', "4Body")
S("$s7SwiftUI12ViewModifierP4body7content4BodyQzAA01_cD8_ContentVyxG_tFTq", "7SwiftUI12ViewModifier", 'b', ".", 'A', "4Body")
S("$s7SwiftUI11ButtonStyleP8makeBody13configuration0F0QzAA0cD13ConfigurationV_tFTq", "7SwiftUI11ButtonStyle", 'b', ".", 'A', "4Body")
S("$s7SwiftUI10AnimatableP14animatableData0cE0QzvgTq", "7SwiftUI10Animatable", 'b', "", 'A', "14AnimatableData")
S("$s7SwiftUI10AnimatableP14animatableData0cE0QzvsTq", "7SwiftUI10Animatable", 'm', "A", '-', "14AnimatableData")
S("$s7SwiftUI14EnvironmentKeyP12defaultValue0F0QzvgZTq", "7SwiftUI14EnvironmentKey", '-', "", 'A', "5Value")
S("$s7SwiftUI14EnvironmentKeyP12_valuesEqualySb5ValueQz_AFtFZTq", "7SwiftUI14EnvironmentKey", '-', "AA", '-', "5Value")
S("$s7SwiftUI13PreferenceKeyP12defaultValue0F0QzvgZTq", "7SwiftUI13PreferenceKey", '-', "", 'A', "5Value")
S("$s7SwiftUI13PreferenceKeyP22_preferenceValuesEqualySb5ValueQz_AFtFZTq", "7SwiftUI13PreferenceKey", '-', "AA", '-', "5Value")
S("$s7SwiftUI14LayoutValueKeyP07defaultD00D0QzvgZTq", "7SwiftUI14LayoutValueKey", '-', "", 'A', "5Value")
S("$s7SwiftUI6LayoutP9makeCache8subviews0E0QzAA0C8SubviewsV_tFTq", "7SwiftUI6Layout", 'b', ".", 'A', "5Cache")
S("$s7SwiftUI6LayoutP11updateCache_8subviewsy0E0Qzz_AA0C8SubviewsVtFTq", "7SwiftUI6Layout", 'b', "I.", '-', "5Cache")
S("$s7SwiftUI5ShapeP4path2inAA4PathVSo6CGRectV_tFTq", "7SwiftUI5Shape", 'b', "", '-', "")
S("$s7SwiftUI19NSViewRepresentableP04makeC07context0C4TypeQzAA0cD7ContextVyxG_tFTq", "7SwiftUI19NSViewRepresentable", 'b', ".", '-', "")
S("$s7SwiftUI19NSViewRepresentableP06updateC0_7contexty0C4TypeQz_AA0cD7ContextVyxGtFTq", "7SwiftUI19NSViewRepresentable", 'b', "..", '-', "")
S("$s7SwiftUI19NSViewRepresentableP15makeCoordinator0F0QzyFTq", "7SwiftUI19NSViewRepresentable", 'b', "", 'A', "11Coordinator")
S("$sSQ2eeoiySbx_xtFZTq", "SQ", '-', "SS", '-', "")
S("$sSH4hash4intoys6HasherVz_tFTq", "SH", 'b', ".", '-', "")
S("$sSH9hashValueSivgTq", "SH", 'b', "", '-', "")
S("$sSH13_rawHashValue4seedS2i_tFTq", "SH", 'b', ".", '-', "")
S("$ss12IdentifiableP2id2IDQzvgTq", "s12Identifiable", 'b', "", 'A', "2ID")
S("$sSE6encode2toys7Encoder_p_tKFTq", "SE", 'b', ".", '-', "")
S("$sSe4fromxs7Decoder_p_tKcfCTq", "Se", '-', ".", 'S', "")
// Native functions that translated code hands such values to, or gets them from.
//   J(function, self, arguments, result, metadata)
// self: 'b' if it is the address of a value whose type is the metadata (N), else '-'. Arguments: '.' one register, '0' '1' '2'
// the address of a value of that type parameter, 'a' 'b' 'c' an escaping closure (two registers) that returns a 0, 1, 2 in
// memory, 'A' one that gets the address of a 0. Result: a type parameter in memory, or '-'. metadata, after the arguments:
// T the type parameters' own, N that of the generic struct, which holds them.
J("$s7SwiftUI7AnyViewVyACxcAA0D0RzlufC", '-', "0", '-', 'T')
J("$s7SwiftUI13AnyShapeStyleVyACxcAA0dE0RzlufC", '-', "0", '-', 'T')
J("$s7SwiftUI7ForEachVA2A4ViewR0_rlE_2id7contentACyxq_q0_Gx_s7KeyPathCy7ElementQzq_Gq0_AKctcfC", '-', "..c", '-', 'T')
J("$s7SwiftUI7ForEachVAA7Element_2IDQZRs_AA4ViewR0_s12IdentifiableADRpzrlE_7contentACyxq_q0_Gx_q0_AIctcfC", '-', ".b", '-', 'T')
J("$s7SwiftUI14GeometryReaderV7contentACyxGxAA0C5ProxyVc_tcfC", '-', "a", '-', 'T')
J("$s7SwiftUI12TimelineViewVA2A0D0R_rlE_7contentACyxq_Gx_q_AC7ContextVyxq__GctcfC", '-', ".b", '-', 'T')
J("$s7SwiftUI7BindingV3get3setACyxGxyc_yxctcfC", '-', "aA", '-', 'T')
J("$s7SwiftUI7BindingV12wrappedValuexvg", 'b', "", '0', 'N')
J("$s7SwiftUI7BindingV12wrappedValuexvs", 'b', "0", '-', 'N')
J("$s7SwiftUI5StateV12wrappedValuexvg", 'b', "", '0', 'N')
J("$s7SwiftUI5StateV12wrappedValuexvs", 'b', "0", '-', 'N')
J("$s7SwiftUI9LazyStateV12wrappedValuexvg", 'b', "", '0', 'N')
J("$s7SwiftUI9LazyStateV12wrappedValuexvs", 'b', "0", '-', 'N')
J("$s7SwiftUI12GestureStateV12wrappedValuexvg", 'b', "", '0', 'N')
