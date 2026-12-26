# Prepares this account of AWS for the labs, or takes everything away again. It is pasted in CloudShell, the
# terminal of the web of AWS, by an administrator. What it makes is only for the labs: a user who cannot enter
# the web, in a group with what the labs need, and its key. The key is only shown closed: it is opened with
# another one that never leaves the computer of the learner.
(
set -eu
action=@action@
name=@name@
region=${AWS_REGION:?This is not CloudShell.}
export AWS_PAGER="" AWS_DEFAULT_REGION="$region"

errors=$(mktemp)
lock=$(mktemp)
trap 'rm -f "$errors" "$lock"' EXIT
ask() { aws "$@" --output text 2> "$errors" || { cat "$errors" >&2; exit 1; }; }
quietly() { aws "$@" > /dev/null 2>&1 || true; }
# Whether there is something: any other failure is not an answer.
has() {
    aws "$@" > /dev/null 2> "$errors" && return
    grep -q NoSuchEntity "$errors" || { cat "$errors" >&2; exit 1; }
    return 1
}
remove_keys() {
    keys=$(ask iam list-access-keys --user-name "$name" --query 'AccessKeyMetadata[].AccessKeyId')
    for id in $keys; do
        ask iam delete-access-key --user-name "$name" --access-key-id "$id"
    done
}

account=$(ask sts get-caller-identity --query Account)

if [ "$action" = remove ]; then
    # The network is the last thing of a lab that is deleted, and the role the last one of those in the account.
    left=$(ask iam list-roles --query "Roles[?starts_with(RoleName, '$name-')].RoleName")
    regions=$(ask ec2 describe-regions --query 'Regions[].RegionName')
    for place in $regions; do
        left="$left$(ask ec2 describe-vpcs --region "$place" --filters "Name=tag:Name,Values=$name-*" --query 'Vpcs[].VpcId')"
    done
    if [ -n "$left" ]; then
        echo "There are still labs. Delete them first in the application." >&2
        exit 1
    fi
    if has iam get-user --user-name "$name"; then
        remove_keys
        quietly iam remove-user-from-group --user-name "$name" --group-name "$name"
        ask iam delete-user --user-name "$name"
    fi
    if has iam get-group --group-name "$name"; then
        quietly iam delete-group-policy --group-name "$name" --policy-name "$name"
        ask iam delete-group --group-name "$name"
    fi
    echo "Nothing is left."
    exit
fi

command -v openssl > /dev/null || sudo dnf install --assumeyes --quiet openssl
has iam get-group --group-name "$name" || ask iam create-group --group-name "$name" > /dev/null
# Always written again, because another version or another certification could need other things.
ask iam put-group-policy --group-name "$name" --policy-name "$name" --policy-document '@policy@'
has iam get-user --user-name "$name" || ask iam create-user --user-name "$name" > /dev/null
ask iam add-user-to-group --user-name "$name" --group-name "$name"

remove_keys
cat > "$lock" <<END
@public@
END
key=$(ask iam create-access-key --user-name "$name" --query 'AccessKey.[AccessKeyId,SecretAccessKey]')
id=${key%%[[:space:]]*}
closed=$(printf %s "${key##*[[:space:]]}" | openssl pkeyutl -encrypt -pubin -inkey "$lock" \
    -pkeyopt rsa_padding_mode:oaep -pkeyopt rsa_oaep_md:sha256 | base64 | tr -d '\n')
echo
echo "Copy this line and paste it in the application:"
echo "{\"account\":\"$account\",\"id\":\"$id\",\"key\":\"$closed\",\"region\":\"$region\",\"mark\":\"@mark@\"}"
)
