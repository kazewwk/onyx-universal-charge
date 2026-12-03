#!/usr/bin/perl
# SPDX-License-Identifier: GPL-2.0-only
# Decode the device-tree archive produced by phase0_supp3.sh (PC side, read-only).
# Usage: perl dt_decode.pl <dt_charging_nodes.tar> <out.tsv>
# Row: node<TAB>property<TAB>length<TAB>kind<TAB>value
# kind = empty | str | u32 | hex ; u32 = big-endian DT cells.
# The tar is read in memory; nothing is extracted to disk.
use strict;
use warnings;
use Archive::Tar;

@ARGV == 2 or die "usage: $0 <tar> <out.tsv>\n";
my ($tarfile, $outfile) = @ARGV;
my $tar = Archive::Tar->new($tarfile) or die "cannot read $tarfile\n";

sub decode {
    my ($raw) = @_;
    return ('empty', '') if length($raw) == 0;
    if ($raw =~ /\0\z/ && length($raw) > 1) {
        my $body = substr($raw, 0, -1);
        if ($body =~ /\A[\x20-\x7e\0]+\z/) {
            my @p = split /\0/, $body, -1;
            return ('str', join(' | ', @p)) unless grep { $_ eq '' } @p;
        }
    }
    if (length($raw) % 4 == 0) {
        return ('u32', join(' ', unpack('N*', $raw)));
    }
    return ('hex', join(' ', map { sprintf '%02x', $_ } unpack('C*', $raw)));
}

my @rows;
for my $f ($tar->get_files) {
    next unless $f->is_file;
    my $name = $f->full_path;
    my ($node, $prop) = $name =~ m{\A(.*)/([^/]+)\z} or next;
    my $raw = $f->get_content;
    my ($kind, $val) = decode($raw);
    push @rows, [$node, $prop, length($raw), $kind, $val];
}
@rows = sort { $a->[0] cmp $b->[0] or $a->[1] cmp $b->[1] } @rows;
open my $out, '>:raw', $outfile or die "cannot write $outfile\n";
print $out "node\tproperty\tlength\tkind\tvalue\n";
print $out join("\t", @$_), "\n" for @rows;
close $out;
my %n = map { $_->[0] => 1 } @rows;
printf "properties: %d nodes: %d\n", scalar(@rows), scalar(keys %n);
