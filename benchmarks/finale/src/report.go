package main

import (
    "bufio"
    "fmt"
    "io"
    "os"
)

func main() {
    in := bufio.NewReader(os.Stdin)
    var bands [3]int
    var served, total, lastRank int
    signature := uint32(2166136261)
    for {
        var rank, id, distance, band int
        n, err := fmt.Fscan(in, &rank, &id, &distance, &band)
        if err == io.EOF && n == 0 { break }
        if err != nil || band < 0 || band >= len(bands) { os.Exit(2) }
        served++
        bands[band]++
        total += distance
        lastRank = rank
        for _, field := range []int{rank, id, distance, band} {
            signature = (signature ^ uint32(field)) * 16777619
        }
    }
    fmt.Printf("served=%d offline=%d ranks=%d cost=%d bands=%d,%d,%d signature=%08x\n",
        served, 15-served, lastRank, total, bands[0], bands[1], bands[2], signature)
}
