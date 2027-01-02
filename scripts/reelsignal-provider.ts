// Test-only SDK transport. Runs inside the isolated API archive.
import { createRequire } from "node:module";
import { resolve } from "node:path";

if (
    !/^mongodb:\/\/127\.0\.0\.1:\d+\/rs_test_[a-f0-9-]+\?directConnection=true$/.test(
        process.env.MongoUri ?? ""
    )
) {
    throw new Error("Disposable database required");
}
const client = createRequire(import.meta.url)(
    resolve("node_modules/@valhalladev/movier/dist/src/requestClient.js")
);
client.graphqlRequest = async (_query: string, { id }: { id: string }) => ({
    title: { id, ratingsSummary: { aggregateRating: 8.6, voteCount: 500 } },
});
function catalogue(
    path: string,
    auth: string | { tmdbApiKey: string },
    options: { language: string }
) {
    if (!["en-US", "fr-FR", "en-GB"].includes(options.language)) {
        throw new Error("Expected localized request");
    }
    const selected = typeof auth === "string" ? auth : auth.tmdbApiKey;
    const title =
        selected === "d".repeat(32)
            ? "Film"
            : selected === "a".repeat(32)
              ? "Personal"
              : selected === "b".repeat(64)
                ? "Bearer"
                : undefined;
    if (!title) {
        const { MovierError } = createRequire(import.meta.url)(
            resolve("node_modules/@valhalladev/movier/dist/src/MovierError.js")
        );
        throw new MovierError("HTTP_ERROR", "Rejected", 401);
    }
    switch (path) {
        case "/find/tt0816692":
            return { movie_results: [{ id: 42 }] };
        case "/movie/42":
            return {
                id: 42,
                poster_path: "/poster.jpg",
                release_date: "2014-10-01",
                title,
                vote_average: 7.5,
                vote_count: 100,
            };
        case "/tv/1399":
            return {
                external_ids: { imdb_id: "tt0944947" },
                first_air_date: "2011-01-02",
                id: 1399,
                name: "Série",
                poster_path: "/series.jpg",
            };
        case "/tv/1399/season/1":
            return {
                episodes: [{ episode_number: 1, name: "Hiver", still_path: "/still.jpg" }],
                poster_path: "/season.jpg",
                season_number: 1,
                show_id: 1399,
            };
        default:
            throw new Error("Unexpected catalogue lookup");
    }
}
client.tmdbGetRequest = (...args: Parameters<typeof catalogue>) =>
    Promise.resolve(catalogue(...args));
