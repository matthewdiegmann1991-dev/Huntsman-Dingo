# Shared Android ELF checks. Caller selects llvm-readelf or readelf.
check_elf() {
  local file="$1" header segments type align offset vaddr offset_low vaddr_low seen=0
  header="$(LC_ALL=C "$readelf" -h "$file")" || return 1
  [[ "$header" =~ Class:[[:blank:]]+ELF64 ]] || return 1
  [[ "$header" =~ Machine:[[:blank:]]+AArch64 ]] || return 1
  segments="$(LC_ALL=C "$readelf" -lW "$file")" || return 1
  while IFS= read -r line; do
    local -a fields=()
    read -ra fields <<< "$line"
    type="${fields[0]:-}"
    [[ "$type" == LOAD ]] || continue
    ((${#fields[@]} >= 8)) || return 1
    offset="${fields[1]}"
    vaddr="${fields[2]}"
    [[ "$offset" =~ ^0x[0-9a-fA-F]{1,16}$ && "$vaddr" =~ ^0x[0-9a-fA-F]{1,16}$ ]] || return 1
    align="${fields[-1]}"
    [[ "$align" =~ ^0x[0-9a-fA-F]{1,8}$ ]] || return 1
    (( align >= 16384 && (align & (align - 1)) == 0 )) || return 1
    # ELF gABI: p_offset and p_vaddr must be congruent modulo p_align.
    # The accepted alignment is a power of two within 32 bits; low 32-bit
    # residues suffice, avoiding signed overflow for unsigned ELF64 fields.
    offset_low="00000000${offset#0x}"
    vaddr_low="00000000${vaddr#0x}"
    offset_low="${offset_low: -8}"
    vaddr_low="${vaddr_low: -8}"
    (( (16#$offset_low & (align - 1)) == (16#$vaddr_low & (align - 1)) )) || return 1
    seen=$((seen + 1))
  done <<< "$segments"
  ((seen > 0)) || return 1
  printf 'ELF_LOAD_ALIGNMENT_PASS file=%s segments=%s minimum_bytes=16384\n' "${file##*/}" "$seen"
}
