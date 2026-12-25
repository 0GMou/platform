# Prepares this account of Oracle Cloud for the labs, or takes everything away again. It is pasted in Cloud
# Shell, the terminal of the web of Oracle, by an administrator. What it makes is only for the labs: a
# compartment, and a user who can only work in it, with a key whose secret part never leaves the computer
# of the learner. The quotas make Oracle itself refuse whatever is not free.
(
set -eu
action=@action@
name=@name@
account=${OCI_TENANCY:?This is not Cloud Shell.}
home=$(oci iam region-subscription list --query 'data[?"is-home-region"]."region-name" | [0]' --raw-output)
export OCI_CLI_REGION="$home"
about="Labs of $name"

quietly() { "$@" > /dev/null 2>&1 || true; }
# What has just been made can take a while to be known.
insist() {
    tries=0
    until "$@" > /dev/null 2> "$errors"; do
        tries=$((tries + 1))
        [ "$tries" -lt 12 ] || { cat "$errors" >&2; exit 1; }
        sleep 5
    done
}
ask() { "$@" --raw-output 2> "$errors" || { cat "$errors" >&2; exit 1; }; }
# Identifier of something with this name, or nothing.
known() { ask "$@" --all --query "data[?name=='$name' && \"lifecycle-state\"=='ACTIVE'].id | [0]"; }
remove_keys() {
    for mark in $(oci iam user api-key list --user-id "$user" --query 'join(`" "`, data[].fingerprint)' --raw-output 2> /dev/null); do
        quietly oci iam user api-key delete --user-id "$user" --fingerprint "$mark" --force
    done
}

errors=$(mktemp)
key=$(mktemp)
trap 'rm -f "$errors" "$key"' EXIT
place=$(known oci iam compartment list --compartment-id "$account")
user=$(known oci iam user list --compartment-id "$account")
group=$(known oci iam group list --compartment-id "$account")
policy=$(known oci iam policy list --compartment-id "$account")
quota=$(known oci limits quota list --compartment-id "$account")

if [ "$action" = remove ]; then
    if [ -n "$place" ]; then
        # The network is the last thing of a lab that is deleted.
        left=$(ask oci network vcn list --compartment-id "$place" --all --query "data[?\"lifecycle-state\"!='TERMINATED'].id | [0]")
        if [ -n "$left" ]; then
            echo "There are still labs. Delete them first in the application." >&2
            exit 1
        fi
    fi
    [ -z "$policy" ] || insist oci iam policy delete --policy-id "$policy" --force
    [ -z "$quota" ] || insist oci limits quota delete --quota-id "$quota" --force
    if [ -n "$user" ]; then
        remove_keys
        [ -z "$group" ] || quietly oci iam group remove-user --group-id "$group" --user-id "$user" --force
        insist oci iam user delete --user-id "$user" --force
    fi
    [ -z "$group" ] || insist oci iam group delete --group-id "$group" --force
    [ -z "$place" ] || insist oci iam compartment delete --compartment-id "$place" --force
    echo "Nothing is left. Oracle can take some minutes to delete the compartment."
    exit
fi

# The labs run what a certification says as an administrator, with the identity that Oracle gives to every
# machine. It is of no use unless the account has given permissions to groups of machines.
groups=$(ask oci iam dynamic-group list --compartment-id "$account" --all --query "join(', ', data[].name)")
if [ -n "$groups" ]; then
    echo "Warning: this account has dynamic groups ($groups). If one of them includes every machine, those of the labs have its permissions too." >&2
fi

make() { "$@" --description "$about" --name "$name" --query data.id --raw-output; }
[ -n "$place" ] || place=$(make oci iam compartment create --compartment-id "$account")
[ -n "$group" ] || group=$(make oci iam group create --compartment-id "$account")
# Some accounts do not admit a user without an address. This one belongs to nobody.
[ -n "$user" ] || user=$(make oci iam user create --compartment-id "$account" 2> /dev/null) ||
    user=$(make oci iam user create --compartment-id "$account" --email "$name@example.com")
quietly oci iam user update-user-capabilities --user-id "$user" --can-use-api-keys true --can-use-console-password false \
    --can-use-auth-tokens false --can-use-smtp-credentials false --can-use-customer-secret-keys false
# It can already be in the group.
quietly oci iam group add-user --group-id "$group" --user-id "$user"
insist sh -c 'oci iam group list-users --compartment-id "$1" --group-id "$2" --all | grep -q "$3"' - "$account" "$group" "$user"

# Always written again, because another version could need other things.
[ -z "$policy" ] || oci iam policy delete --policy-id "$policy" --force
allow="Allow group id $group to"
statements="[\"$allow manage instance-family in compartment id $place\",
\"$allow manage volume-family in compartment id $place\",
\"$allow manage virtual-network-family in compartment id $place\",
\"$allow read resource-availability in tenancy\",
\"$allow inspect compartments in tenancy\",
\"$allow inspect tenancies in tenancy\"]"
insist oci iam policy create --compartment-id "$account" --name "$name" --description "$about" --statements "$statements"

[ -z "$quota" ] || oci limits quota delete --quota-id "$quota" --force
statements="[\"zero compute-core quotas in compartment $name\",
\"zero compute-memory quotas in compartment $name\",
\"set compute-core quota standard-a1-core-count to @processors@ in compartment $name\",
\"set compute-core quota standard-a1-core-regional-count to @processors@ in compartment $name\",
\"set compute-memory quota standard-a1-memory-count to @memory@ in compartment $name\",
\"set compute-memory quota standard-a1-memory-regional-count to @memory@ in compartment $name\",
\"set block-storage quota total-storage-gb to @disk@ in compartment $name\",
\"set block-storage quota backup-count to @copies@ in compartment $name\"]"
insist oci limits quota create --compartment-id "$account" --name "$name" --description "$about" --statements "$statements"

remove_keys
cat > "$key" <<END
@public@
END
fingerprint=$(oci iam user api-key upload --user-id "$user" --key-file "$key" --query data.fingerprint --raw-output)
echo
echo "Copy this line and paste it in the application:"
echo "{\"account\":\"$account\",\"user\":\"$user\",\"fingerprint\":\"$fingerprint\",\"region\":\"$home\",\"place\":\"$place\",\"mark\":\"@mark@\"}"
)
