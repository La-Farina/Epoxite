import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.util.ArrayList;
import java.util.List;

public final class Dispatch {
    public static void main(String[] args) throws Exception {
        BufferedReader reader = new BufferedReader(new InputStreamReader(System.in));
        List<int[]> stops = new ArrayList<>();
        String line;
        while ((line = reader.readLine()) != null) {
            String[] parts = line.split(" ");
            int id = Integer.parseInt(parts[0]);
            int distance = Integer.parseInt(parts[1]);
            if (distance >= 0) stops.add(new int[]{id, distance});
        }
        stops.sort((a, b) -> a[1] == b[1] ? Integer.compare(a[0], b[0]) : Integer.compare(a[1], b[1]));
        int rank = 0, prior = -1;
        for (int[] stop : stops) {
            if (prior != stop[1]) ++rank;
            prior = stop[1];
            int band = prior <= 100 ? 0 : prior <= 1000 ? 1 : 2;
            System.out.println(rank + " " + stop[0] + " " + prior + " " + band);
        }
    }
}
