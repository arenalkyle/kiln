READ_BY_CRATES=''

document_kind() {
    local listed folder found=
    while read -r listed folder; do
        if [ "$listed" = "$1" ]; then
            echo "crate $folder"
            found=1
        fi
    done <<< "$READ_BY_CRATES"
    [ -z "$found" ] || return 0
    case $1 in
        docs/* | LICENSE) echo document ;;
        */*) echo other ;;
        *.md) echo document ;;
        *) echo other ;;
    esac
}
