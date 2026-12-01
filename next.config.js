'use strict';

module.exports = {
    output: 'export',
    basePath: process.env.BASE_PATH || '',
    trailingSlash: true,
    images: {
        formats: ['image/avif', 'image/webp'],
        unoptimized: true,
    },
};
