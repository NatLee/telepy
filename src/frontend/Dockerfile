# syntax=docker/dockerfile:1
# Node 24：有安全修補的 LTS（到 2028-04）；Node 20 在 2026-04 就停止支援了。升版時兩個階段一起改。
# Node 24: an LTS that still gets security fixes (until April 2028); Node 20 went out of support in April 2026. Change both stages together.
FROM node:24-alpine AS builder

WORKDIR /app
COPY package*.json ./
# npm 的下載快取放在 BuildKit cache mount（#54），不進 layer；npm ci 依 lockfile 安裝（可重現）。
# The npm download cache lives in a BuildKit cache mount (#54); npm ci installs exactly the lockfile.
RUN --mount=type=cache,id=telepy-npm,target=/root/.npm \
    npm ci --no-audit --no-fund

COPY . .
# Next.js bakes NEXT_PUBLIC_* at build time; pass via: docker compose build --build-arg NEXT_PUBLIC_GOOGLE_CLIENT_ID=your-client-id
ARG NEXT_PUBLIC_GOOGLE_CLIENT_ID
ENV NEXT_PUBLIC_GOOGLE_CLIENT_ID=${NEXT_PUBLIC_GOOGLE_CLIENT_ID}
# Next.js 的增量編譯快取（.next/cache）也跨 build 保留。/ Next's incremental build cache survives too.
RUN --mount=type=cache,id=telepy-next-cache,target=/app/.next/cache \
    npm run build

# Production image
FROM node:24-alpine AS runner

WORKDIR /app

ENV NODE_ENV=production

# Copy necessary standalone files
COPY --from=builder /app/.next/standalone ./
COPY --from=builder /app/.next/static ./.next/static
COPY --from=builder /app/public ./public

EXPOSE 3000

CMD ["node", "server.js"]
