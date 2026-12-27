#!/usr/bin/env perl
# How a machine falls apart, for the panel of the recovery points: perl docs/presentation/fall.pl [seed]
#
# It lets its units fall on the tile and on the floor, with their weight, their bounces and their
# friction, and writes where each one is into fall.txt. draw.pl only reads that file, so this is run
# only to get another fall: each seed gives a different one. Not all can be drawn, because the same
# unit has to be in front of another from beginning to end, and it says so.
#
# Each line is a moment, with 12 numbers for each unit: its corner and its three edges.
use strict;
use warnings;
use FindBin;

my @SIZE = (5, 5, 1.9);
my ($UNITS, $FRAMES, $SECONDS, $STEP) = (5, 24, 2.1, 1 / 400);
my ($GRAVITY, $BOUNCE, $FRICTION) = (75, .12, .42);
my @TILE = (7, 7, 0, 10, 10, .7);

sub dot { $_[0][0] * $_[1][0] + $_[0][1] * $_[1][1] + $_[0][2] * $_[1][2] }
sub cross { my ($a, $b) = @_; [$a->[1] * $b->[2] - $a->[2] * $b->[1], $a->[2] * $b->[0] - $a->[0] * $b->[2], $a->[0] * $b->[1] - $a->[1] * $b->[0]] }
sub plus { my ($a, $b, $k) = @_; $k //= 1; [map { $a->[$_] + $b->[$_] * $k } 0 .. 2] }
sub unit { my $a = shift; my $l = sqrt(dot($a, $a)); $l > 1e-9 ? [map { $_ / $l } @$a] : [0, 0, 0] }

# A body: its center, its three axes, how it moves and how it turns. One without weight does not move.
sub body { my ($center, $size, $weight) = @_; my @h = map { $_ / 2 } @$size;
    my @inertia = map { my ($a, $b) = @h[($_ + 1) % 3, ($_ + 2) % 3]; $weight ? 3 / ($a * $a + $b * $b) : 0 } 0 .. 2;
    { at => $center, axes => [[1, 0, 0], [0, 1, 0], [0, 0, 1]], v => [0, 0, 0], w => [0, 0, 0], h => \@h, light => $weight ? 1 : 0, inertia => \@inertia, reach => sqrt(dot(\@h, \@h)) } }
# What a push does to how it turns.
sub turned { my ($body, $torque) = @_; my $out = [0, 0, 0]; $out = plus($out, $body->{axes}[$_], dot($torque, $body->{axes}[$_]) * $body->{inertia}[$_]) for 0 .. 2; $out }

# The points of a box that can touch something.
my @TOUCH; for my $x (-1, -.5, 0, .5, 1) { for my $y (-1, -.5, 0, .5, 1) { push @TOUCH, [$x, $y, $_] for -1, 1 } }

sub touch { my ($a, $b, $point, $normal, $depth) = @_;
    my ($ra, $rb) = (plus($point, $a->{at}, -1), plus($point, $b->{at}, -1));
    my $speed = plus(plus($a->{v}, cross($a->{w}, $ra)), plus($b->{v}, cross($b->{w}, $rb)), -1);
    my $push = sub { my ($way, $much) = @_;
        $a->{v} = plus($a->{v}, $way, $much * $a->{light}); $a->{w} = plus($a->{w}, turned($a, cross($ra, $way)), $much);
        $b->{v} = plus($b->{v}, $way, -$much * $b->{light}); $b->{w} = plus($b->{w}, turned($b, cross($rb, $way)), -$much) };
    my $heavy = sub { my $way = shift; $a->{light} + $b->{light} + dot(cross(turned($a, cross($ra, $way)), $ra), $way) + dot(cross(turned($b, cross($rb, $way)), $rb), $way) };
    my $in = dot($speed, $normal); my $wanted = ($in < -6 ? -$BOUNCE * $in : 0) + ($depth > .03 ? ($depth - .03) * 12 : 0); return if $in >= $wanted;
    my $much = ($wanted - $in) / $heavy->($normal) * .5; $push->($normal, $much);
    my $along = plus($speed, $normal, -$in); my $slide = sqrt(dot($along, $along)); return if $slide < 1e-6; my $way = unit($along);
    my $stop = $slide / $heavy->($way) * .5; my $most = $FRICTION * $much; $push->($way, -($stop < $most ? $stop : $most)) }

sub meet { my ($a, $b) = @_; my $far = plus($a->{at}, $b->{at}, -1); my $reach = $a->{reach} + $b->{reach}; return if dot($far, $far) > $reach * $reach;
    for my $t (@TOUCH) { my $p = $a->{at}; $p = plus($p, $a->{axes}[$_], $t->[$_] * $a->{h}[$_]) for 0 .. 2; my $d = plus($p, $b->{at}, -1); my ($axis, $sign, $least);
        for (0 .. 2) { my $in = dot($d, $b->{axes}[$_]); my $left = $b->{h}[$_] - abs $in; if ($left <= 0) { $least = undef; last } ($axis, $sign, $least) = ($_, $in < 0 ? -1 : 1, $left) if !defined $least || $left < $least }
        touch($a, $b, $p, [map { $_ * $sign } @{ $b->{axes}[$axis] }], $least) if defined $least } }

sub fall { my $seed = shift; srand $seed; my $any = sub { my ($from, $to) = @_; $from + rand($to - $from) };
    my $tile = body([map { $TILE[$_] + $TILE[$_ + 3] / 2 } 0 .. 2], [@TILE[3 .. 5]], 0); my $floor = body([12, 12, -20], [200, 200, 40], 0);
    my @units = map { body([12, 12, $TILE[5] + .95 + $_ * 2.1], \@SIZE, 1) } 0 .. $UNITS - 1;
    # What held them goes away, and each one leaves to one side: right, left and front. The higher, the further.
    for my $i (1 .. $#units) { my $way = (0, .8, 0, 1.57, .8)[$i] + $any->(-.4, .4); $units[$i]{v} = [cos($way) * $any->(6, 14), sin($way) * $any->(6, 14), 0]; my $spin = $any->(.4, 2.2); $units[$i]{w} = [-sin($way) * $spin, cos($way) * $spin, $any->(-1.3, 1.3)] }
    my @frames; my $steps = int($SECONDS / $STEP); my $each = int(1 / $FRAMES / $STEP + .5);
    for my $step (0 .. $steps) {
        push @frames, [map { my $u = $_; my $corner = $u->{at}; $corner = plus($corner, $u->{axes}[$_], -$u->{h}[$_]) for 0 .. 2; [$corner, map { my $i = $_; [map { $_ * $SIZE[$i] } @{ $u->{axes}[$i] }] } 0 .. 2] } @units] if $step % $each == 0;
        for my $u (@units) { $u->{v}[2] -= $GRAVITY * $STEP }
        for my $i (0 .. $#units) { my $u = $units[$i]; for my $t (@TOUCH) { my $p = $u->{at}; $p = plus($p, $u->{axes}[$_], $t->[$_] * $u->{h}[$_]) for 0 .. 2; touch($u, $floor, $p, [0, 0, 1], -$p->[2]) if $p->[2] < 0 } meet($u, $tile); $_ != $i && meet($u, $units[$_]) for 0 .. $#units }
        for my $u (@units) { my $calm = $step * $STEP > 1.1 ? .97 : .9995; $_ *= $calm for @{ $u->{v} }, @{ $u->{w} }; $u->{at} = plus($u->{at}, $u->{v}, $STEP);
            my @new = map { plus($_, cross($u->{w}, $_), $STEP) } @{ $u->{axes} }; $new[0] = unit($new[0]); $new[2] = unit(cross($new[0], $new[1])); $new[1] = cross($new[2], $new[0]); $u->{axes} = \@new } }
    return \@frames }

sub corners { my ($c, @e) = @{ $_[0] }; map { my $n = $_; my $p = $c; $n & 1 << $_ and $p = plus($p, $e[$_]) for 0 .. 2; $p } 0 .. 7 }
# Which of two is in front, seen from (1, 1, 1): 1 is the first, -1 the second, 0 neither.
sub front { my ($one, $two) = @_; my @a = corners($one); my @b = corners($two); my @seen = map { [map { [($_->[0] - $_->[1]) * .866, ($_->[0] + $_->[1]) / 2 - $_->[2]] } @$_] } \@a, \@b;
    for my $axis ([1, 0], [0, 1], [.5, .866], [.5, -.866]) { my @r = map { my @v = sort { $a <=> $b } map { $_->[0] * $axis->[0] + $_->[1] * $axis->[1] } @$_; [@v[0, -1]] } @seen; return 0 if $r[0][1] <= $r[1][0] + .1 || $r[1][1] <= $r[0][0] + .1 }
    my ($best, $who) = (-1e9, 0); my @normals = (map { unit($_) } @$one[1 .. 3], @$two[1 .. 3]); push @normals, map { my $x = $_; map { unit(cross($x, $_)) } @$two[1 .. 3] } @$one[1 .. 3];
    for my $n (@normals) { next if dot($n, $n) < .5; my @r = map { my @v = sort { $a <=> $b } map { dot($_, $n) } @$_; [@v[0, -1]] } \@a, \@b; my $see = $n->[0] + $n->[1] + $n->[2]; next if abs $see < .05;
        my ($first, $second) = ($r[0][0] - $r[1][1], $r[1][0] - $r[0][1]); ($best, $who) = ($first, $see > 0 ? 1 : -1) if $first > $best; ($best, $who) = ($second, $see > 0 ? -1 : 1) if $second > $best }
    return $best < -.45 ? 0 : $who }

# The order in which they are drawn, if one is good for the whole fall.
sub order { my $frames = shift; my %over;
    for my $f (@$frames) { for my $i (0 .. $UNITS - 1) { for my $j ($i + 1 .. $UNITS - 1) { my $who = front($f->[$i], $f->[$j]) or next; my $key = "$i $j"; return if ($over{$key} //= $who) != $who } } }
    my @left = 0 .. $UNITS - 1; my @order; while (@left) { my ($next) = grep { my $i = $_; !grep { my $j = $_; $j != $i && ($i < $j ? ($over{"$i $j"} // 0) == 1 : ($over{"$j $i"} // 0) == -1) } @left } @left; return unless defined $next; push @order, $next; @left = grep { $_ != $next } @left } return \@order }

my $seed = $ARGV[0] // 1007; my $frames = fall($seed); my $order = order($frames) or die "The fall $seed cannot be drawn\n";
open my $file, '>', "$FindBin::Bin/fall.txt" or die $!; print $file join(' ', @$order), "\n";
print $file join(' ', map { sprintf('%.2f', $_) =~ s/\.?0+$//r =~ s/^-0$/0/r } map { map { @$_ } @$_ } @$_), "\n" for @$frames;
