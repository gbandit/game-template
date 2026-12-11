# Pinned by digest for the golden build cache; see backend/Dockerfile.
FROM oven/bun:1-alpine@sha256:da816670775f4c2b4e990b6b1847cf5540dcdc721a42033dd331ce7a88ba6a3b AS build

WORKDIR /app
COPY package.json bun.lock ./
# Not --frozen-lockfile: what bun.lock lists stays pinned, and a dependency
# added to package.json without updating the lockfile is resolved here, so
# adding one never needs Bun installed locally.
RUN --mount=type=cache,target=/root/.bun/install/cache bun install

COPY . .
RUN bun run build

# This image is only a build artifact for gbandit: put the static frontend
# bundle in /out, and the platform will publish and serve it from the edge proxy.
FROM scratch
COPY --from=build /app/dist /out
