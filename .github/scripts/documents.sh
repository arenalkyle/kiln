READ_BY_CRATES=''

document_kind() {
    local listed folder
    while read -r listed folder; do
        if [ "$listed" = "$1" ]; then
            echo "crate $folder"
            return
        fi
    done <<< "$READ_BY_CRATES"
    case $1 in
        docs/* | LICENSE) echo document ;;
        */*) echo other ;;
        *.md) echo document ;;
        *) echo other ;;
    esac
}
